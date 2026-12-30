# RIPR-SPEC-0297: Display and Debug fmt dispatch reach

Status: proposed

Owner: product / analysis

Created: 2026-10-21

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #8999 (dogfood: test asserting the exact Debug string is not linked to the
  changed `impl Debug::fmt`)
- #5334 (pinned text of a returned error)
- #22858 (a new text that one check needs)

Linked PRs:

- #9026

Support-tier impact:

- No tier change. This adds one admission route to the existing
  `direct_owner_call` relation. It adds no oracle kind, class, relation
  reason or limitation kind, and no actionability widening.
- Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `.ripr/traceability.toml` and
  `policy/doc-artifacts.toml`.
- No schema version bump and no new wire shape.

## Problem

A changed `impl Display for T` / `impl Debug for T` method `fmt` is never
named by its tests: `format!("{:?}", err)`, `err.to_string()` and
`write!(out, "{}", err)` run it through the formatting machinery. Name-based
call matching therefore reported "no test is seen calling fmt" even when a
test asserted the exact formatted string.

## Behavior

A test is related to a changed `fmt` as `direct_owner_call` only when every
link is established from syntax:

1. The owner is `fmt` of a `Display` or `Debug` impl; generic arguments of
   the self type are ignored.
2. Exactly one indexed `fmt` carries that trait and self type, and exactly
   one `struct`/`enum`/`union`/`type` of that name is declared in the index
   (a same-named type elsewhere, for example with a derived `Debug`, refuses).
3. A formatting macro (`format`, `format_args`, `print(ln)`, `eprint(ln)`,
   `write(ln)`), not rebound by `macro_rules!` or a non-std `use`, has a
   placeholder whose trait matches the impl (`{}` for `Display`, `{:?}` for
   `Debug`), or `.to_string()` is called for `Display` when no indexed
   `to_string` belongs to an impl of the type.
4. The placeholders account for every positional argument and every named
   argument exactly; width/precision arguments (`$`, `*`) refuse. On the
   helper-value route below, a character followed by an alignment marker is
   read as the fill, not an argument (`{:*^20}`).
5. The argument is built as the type by a struct literal, tuple struct, enum
   variant, the bare type name, or a `let` initialized that way or annotated
   with the type. Associated consts and factory functions are not typed,
   except a path call `Type::name(..)` (bare or `crate`/`self`/`super`
   prefix, nothing chained) to an inherent associated fn the index declares
   once, without `self`, synchronously, returning exactly `Self` or the type.
   Path prefixes before the type must be lowercase module segments, so a
   variant named like the type (`Error::DecodeError(..)`,
   `crate::Error::DecodeError(..)`) is not the type.
6. A named operand is typed only when its identifier appears in the test
   body solely at the single typed `let [mut] name` and as an argument of a
   formatting macro or the receiver of `.to_string()`. Any other whole-word
   occurrence (a pattern, closure or `fn` parameter, struct shorthand, match
   arm, another expression or call) leaves it untyped. This is a closed list
   of allowed shapes, not an enumeration of binders. Macro arguments count
   only when plain: arguments containing a block, closure, `match`, `if`,
   `let` or `=>` never vouch for an occurrence, so a binder inside an
   enclosing macro's block is refused (a nested macro is judged on its own
   arguments).

Existing shadow checks for the owner's type and trait still apply. Derived
`Debug` has no indexed `fmt` owner and is out of scope.

### A value built by a test-side helper (#5334)

`let version = version("1.2"); format!("{}", version)` types its value through
a helper of the test crate (`tests/util/mod.rs`, `fn version(text: &str) ->
Version`). An expression, or an unannotated `let` initializer, that is exactly
one bare call `helper(..)` is the owner's self type only when all of these hold:

- The call means that `fn` by the module-helper reading: a top-level, visible,
  `cfg`-free free function of the one module file the integration-test root
  mounts with `mod m;` and imports with its only glob `use crate::m::*;`,
  called directly by the test, with no other function of the name in the
  workspace. No pattern, closure, nested item or import of the test binds the
  name anywhere a call of it is in scope; `let version = version(..)` binds
  after its own call.
- The helper takes no generic parameters or `where` clause, is not `async`,
  `const`, `unsafe` or `extern`, and declares exactly `T` or `krate::T` as its
  return type.
- A bare `T` is bound by the one import of the name in the helper's file, a
  top-level, attribute-free, unrenamed `use krate::T;`. The helper's file holds
  no glob, no item named `T`, nothing that rebinds `krate`, no macro definition
  or item-position macro call and no `extern crate`.
- `krate` is the name the test imports the library of the owner's package by,
  that manifest leaves it unambiguous (no `[lib] name` apart from the package
  name, no dependency key equal to it), the test is in the owner's package, and
  that package's `src/lib.rs` declares `T` at top level without `cfg`, or
  re-exports it by one unrenamed `pub use` of the module that declares it.

A `let` initialized by such a call keeps the binding typed when the only extra
occurrence of its name is that callee (`let version = version("1.2");`). The
other guards of this spec are unchanged.

This route applies only **below** `fmt`: the changed owner is a function
`fmt` calls, directly or through further direct calls, and is not itself a
`Display`/`Debug` `fmt`. It adds reach only. The pinned-output route below
never reads a helper-built receiver, and the production-caller hop does not
either.

**The closed rule.** A helper-built value only turns a reading with no related
test into at most a weak reading; any finding the other rules already relate
reads exactly as before. ripr decides it where the finding is assembled, not
route by route: when the helper typing related any test for a probe, the probe
is first classified with the helper typing off. If that reading relates any
test (a `weak_token_substring` one included), it is the finding, unchanged, and
the helper value adds no row, reach, oracle or confirmation to it. Only when it
relates no test does the finding with the helper value apply, and that finding
is never `exposed`.

In that case the test is related as `helper_owner_call` and is reach evidence
only. `fmt` may take a branch that never calls the changed function, and ripr
does not read which, so none of its assertions confirms observation (no shared
token or literal, effect observer, field or argument read, or pin) and none
counts above a weak oracle for the change. The observe stage reads `unknown`,
and a row whose assertions matched nothing reads `observation_unconfirmed`.

A change inside `fmt` itself is **not** related through a helper value and
reads as if the helper were unknown. The typing shows that `fmt` runs, not
which of its branches do (a `width()` branch a test never takes), so it is no
evidence for a changed line of that body.

Named limits (each leaves the test unrelated): a change inside `fmt` itself;
a helper declared in the test file itself; a helper returning a wrapper the
test unwraps, or a call followed by anything (`?`, `.unwrap()`, a field or
method); a path-qualified or turbofish call; a `use krate::module::T;` or
renamed import; a type declared in an inline module, a custom `[lib] path`
root, or a root with a glob `pub use` beside a module declaration; a test in
another package than the owner; the production-caller hop (#18342). In a
virtual workspace with more than one member, a private function under `fmt`
is related to no formatting test, whether the value is helper-built or a
struct literal.

### Pinned Display output (#9608)

Reach alone leaves a changed `Display::fmt` that only calls
`write!(f, "literal", args)` at `weakly_exposed`: the `write!` is not a
returned value, and the test never names `fmt`. Three links close that read, and
all are required:

- Propagation. When the owner is a `fmt` whose whole body is one
  `write!` into its own formatter parameter, with a string-literal format and
  arguments free of macros, closures, blocks, branches, `?` and `.await`, and no
  `format!` or `write!` binding in the file, the same direct-output witness as
  a `format!` tail completes (`fmt_write_owner_tail`).
- Observation. An exact-value `assert_eq!` whose one side is a string literal
  and whose other side is `value.to_string()`, with `value` typed as the owner's
  self type by the strict rule above, pins the whole text the owner writes. It is
  admitted only for `Display` and only when no inherent `to_string` competes.
  `use std::fmt;` does not defeat the pin, because a test never calls `fmt` by
  that bare name.

- Stimulus (#9836). The original lexical literal-edit boundary stays the
  withholding ceiling for placeholder, argument and cancelling-fragment edits;
  the syntax-backed reader can also admit a fixed-fragment edit the lexical
  scanner mis-parsed (a quote-bearing character-literal argument), which keeps
  its credit because an exact whole-output pin observes a real fixed-fragment
  change. Ordinary string tokens must validate and decode. The template
  retains identical ordered placeholder groups after Unicode/ASCII decoding;
  doubled braces form fixed output; a brace may be the fill character before an
  alignment marker. Groups and fixed fragments compare by their written source.
  Exactly one fixed fragment differs and all other source tokens, including
  arguments and placeholder groups, stay unchanged; re-spelling fixed text prints
  the same output and keeps the pin (corpus row `idiom-display-string-pin`),
  while re-spelling a placeholder is a group edit and withholds.
  Cancelling edits across multiple fragments, argument-string edits
  that precision can hide, malformed literals/groups and raw strings withhold
  credit. Nested argument replacements in a width or precision (`{:{}}`,
  `{:.{}}`) are valid format syntax this reader does not interpret: they
  withhold credit as a named conservative gap, not as malformed input.
  This is withhold-only and does not interpret the full format-specifier
  grammar. Public API controls and the real-producer honesty fixture discriminate
  the original placeholder false-credit case.

A `format!` or `{}` side, a computed expected string and a weaker assertion
such as `ends_with` gain no display-string pin support here. Unsafe edits in a
Display write tail also cannot recover discriminator credit through generic
token overlap, and no owner-pin route (helper-chain entry, field projection or
fallible receipt) confirms such an edit without an admitted output pin. Existing assertion provenance stays intact: the missing evidence
is observation of the changed output, not execution or macro binding. Debug
owners retain their prior handling. No actionability widens.

### Pinned text of an error or a built value (#5334)

`assert_eq!(parse("").unwrap_err().to_string(), "input was empty")` names
neither `fmt` nor the error's type, so no typing rule above relates it, and a
changed message read "No reachable tests were found". The pin is credited, as
`helper_owner_call` and `exposed`, when all of these hold:

- Writers. The changed `Display::fmt`, in its old and its new version, holds
  `match` and `if`/`else` selections that end in one
  `write!(f, "literal", ..)`, `f.write_str("literal")` or `f.pad("literal")` into
  its own formatter.
  A body that only selects a literal with `let text = match ..;` and then writes
  `text` once is read as those literals. Selectors do not name the formatter.
  Any other branch, such as `inner.fmt(f)`, may write anything. A workspace
  `macro_rules! write` refuses the whole `fmt`.
- Text. A placeholder may write anything. With that reading, the pinned text can
  be written by the changed line and no other writer of the new `fmt`, and by no
  writer of the old one. A test that still expects the old text is credited the
  other way round. The assertion then cannot hold with both texts, whatever the
  test's input is, so the input is not read.
- One line. The changed line is the only changed line that supplies the pinned
  text, and its own literal is new. When a selected literal and the tail that
  prints it both changed, when only the tail did, or when two lines of one literal
  did, the text does not say which line the test needs, and none is credited.
- Guard. A `predicate` finding on the line keeps its own reading when the branch's
  conditions or format arguments changed too: the text shows which branch wrote
  it, not where a changed condition turns. A
  widened pattern, a guard without a comparison or a changed format argument on a
  reworded line has no finding of its own, so that line's credit says nothing
  about it.
- Built value. The test formats a value of the `impl`'s self type `T`:
  `T::Variant`, `T(..)`, `T { .. }`, or a call of a free function or an inherent
  `Type::name(..)` declared to return `T` or `&T`, itself, by reference, or through
  the test's only binding of a name to it. `T`, the function and its return type
  are followed by the Names rule below. When the test spells a variant and the
  value cannot be replaced before it is formatted, a `match self` arm whose pattern
  names only other variants (`Self::Other(..)` or `T::Other(..)`) cannot run, so
  what it may write does not matter. Neither can an arm below an unguarded one that
  takes every value of the variant with `_`, `..`, `ref name` or `mut name`, as long
  as the diff leaves every pattern and condition of `fmt` as it was. A bare name may
  be a constant, and a variant behind a `cfg` counts as any value. When the diff
  changes a pattern or condition and an old one spans lines, every arm may run.
  No other part of the value is read. A binding
  declared as any type but `T` (`let text: &str = &T(..)`), which may convert the value,
  a value behind `&mut` as a spelled variant, and a `T` with parameters are not read.
- Producer. Or the value is the `Err` of a direct call: `f(..).unwrap_err()`,
  `f(..).expect_err(..)`, `f(..).err().unwrap()`, or the test's only binding of a
  name to one of those. The call runs a workspace function that returns
  `Result<_, T>` for the `impl`'s bare self type `T`, itself or through an alias. The function is one of:
  - a free function declared in the item list of the `impl` that the test's call
    reaches (the RIPR-SPEC-0197 call identity);
  - any other free function;
  - an inherent `Type::name(..)` that the test may call, which wins over any
    trait's function;
  - the `from_str` of the standard `FromStr` impl of `Type`, for
    `"..".parse::<Type>()` on a string literal.
- Names. Outside the first form, every name (the function, `Type`, `Result`, the
  error in the signature and the self type of the `impl`) is followed from a
  crate root down its `mod` items and through its `use` items and aliases to
  one declaration. An explicit, ungated binding that the asking module may see
  settles a name in its namespace: a second one in the same module does not
  compile, and it wins over globs and the prelude. A name without one is read
  through the module's globs, each re-export of which must be visible to every
  module on the way, only when none of the modules read holds a gated binding of
  the name, a gated glob, an item macro call, an `extern` block, or an attribute
  or derive macro whose name is not a well-known one. A name that ends in a gated item,
  a macro's item, a block's item or a crate outside the workspace is unknown, and
  so is a `Type` with parameters.
- Build. In the first form a `cfg` on the way to the `impl` refuses the credit.
  In the others the walk from the crate root has shown that every module on the
  way, the `impl` and its `fmt` are built as written. `cfg_attr` counts as written
  when all it adds is inert (`no_std`, `doc(..)`, `derive(..)`, `serde(..)`).
- Formatting. One side is `v.to_string()`, or the test's only, immutable binding
  of a name to that, to `format!("{}", v)` or to `format!("{v}")`. The other side
  is a string literal, or `.to_string()` or `.to_owned()` of one. No `to_string`
  of the type or of a workspace trait competes, and no macro can declare one, and the diff
  removes none from the file.
- Execution. The assertion is a statement of the test's own body, in a test with
  no `return`, and passes the RIPR-SPEC-0197 assertion admission. A `?` or a
  process exit before it is not read.

Recorded limits, which keep the reading they had:

- a value taken from a constant, a field, a collection, a table loop or
  `Ok(..)`, `v.clone()`, an `assert!(v.to_string() == "..")`, and
  `format!("{}", v)` in a test file with a glob import;
- words added around a placeholder (`"{}: {}"` to `"invalid {}: {}"`): the old
  placeholder may have written them;
- an attribute in the body of `fmt`;
- a body with a statement before its last expression other than the one `let`
  above, such as an early `return` or `f.write_str("a")?;` before the `match`;
- `Type::from_str(..)` of the trait's function, an `async` function, a function or
  type with parameters that the error depends on, and a name that ends where the
  Names rule stops: under a `cfg` other than `cfg(test)`, in a macro, in an
  edition-2015 crate, in a module file of a test target (`tests/suite/main.rs`
  too), or in a file that both `lib.rs` and `main.rs` declare;
- the test is in another file of a binary crate without a library, in `src/bin/`, or in a
  `#[cfg(test)] #[path]` module, or a library's own unit test calls a
  dev-dependency;
- a sibling module calls a `pub(super)` function, or the function's module names the
  error's variants through `use Error::*;`;
- the same diff also changes what the pin reached before in another way: the
  type that the function returns, an alias, an import, a manifest, the function
  that the path names, a constant or function that becomes a variant, or a
  `to_string` removed from another file. The pin then
  held before the change too, though it does notice the text alone;
- a dependency on a workspace member and one on a crate outside it take the same
  name on different platforms: the member is read;
- a derive or attribute in the module of the function that is not a well-known one,
  or an item macro call there, since either could make a `Result`;
- the root brings a `write!` of its own in with `#[macro_use] extern crate`, or the
  library sets `harness = false`: neither is read;
- a name that needs more than 20,000 item lists;
- a derive macro adds a `to_string` to the error type itself: it wins over the
  `Display` one and is not seen;
- a trait of a crate outside the workspace has a by-value `to_string(self)` and is
  imported by the test: it wins over the `Display` one and is not seen;
- a `match` or `map_err` takes the error out, or the match is partial, such as
  `contains`;
- only the tail's text around a selected literal changed, the tail's literal has
  several lines, or a longer literal gained or lost a line or changed on a line
  without a quote;
- a branch writes only a placeholder, as `write!(f, "{inner}")` does for a wrapped
  error, since it may write any text;
- for a function in the item list of the `impl` that the Names rule does not
  settle either, the declaring file has a `type Result<T> = ..` alias or a standard-library glob,
  or the `impl` is beside a macro call or a workspace glob while some workspace
  macro may declare a `Result`;
- a free `to_string` function is anywhere in the workspace.

### A new text that one check needs (#22858)

A test often spells out a message that is written many calls away, behind a
trait object or in a program it starts. No call is followed here. When the
changed line holds the only copy of the text, a passing check that needs the
text ran that line and fails without it, so the finding reads `exposed`.

The changed line is read when all of this holds:

- The finding's expression, or the body of its match arm, holds exactly one string
  literal, and that literal stands whole on added lines. A line with `if`,
  `match`, a loop, `&&` or `||` is not read, and a changed condition never is.
- The line hands on nothing but the text: no number, no `true` or `false`, and no second
  argument or field. In `Er::new(404, "..")` the check of the text says nothing about
  the number. The arguments of a printing macro such as `format!` or `write!` count as text.
- The literal has a run of at least three words and twelve bytes between its `{}` fields
  and escapes, and the run is no message of the standard library or a common crate.

The check is one of these, as a statement of its own in the body of a test that
always runs. A program check may also stand in a `for` loop over a written, filled array. The check is not in a branch,
another loop or a closure, not behind an early exit
and not under a `cfg` that a test build may leave out, and the test is not ignored:

- `assert_eq!` with the literal on one side, or `==` in `assert!`;
- `assert!(value.contains(".."))`, `starts_with` or `ends_with`, also joined with `&&`;
- an inline `insta` snapshot (`@".."`);
- `#[should_panic(expected = "..")]`;
- `.stdout(..)` or `.stderr(..)` behind `.assert()` in a file that names `assert_cmd`,
  with the text itself or a `predicates` function that requires it.

A check for a part of the output does not credit a line with a `{}` field, because it
says nothing about the value of the field.

Every other source of the text is ruled out:

- no removed line of the diff holds it, whatever its spacing or quotes;
- no other place in the Rust files of the workspace outside test functions holds it, and no other
  string there holds two or more of its neighbouring words, which a template could complete;
- in the test it stands only where a check expects it, and the test's other strings
  leave at least two of its words out;
- no data file or template of the workspace holds it. A workspace too large to
  search counts as one that does.

The test is listed first, with the relation `helper_owner_call`.

Recorded limits, which keep the reading they had: a check through a project's own
output builder, `snapbox`, a snapshot file, a row of a table, a constant that holds
the text, and a run that does not see the whole diff or workspace. Not seen: a dependency
outside the listed messages that prints the same words, and a generated name whose
words are the text.

### A helper whose one caller is a `fmt` (#8999)

A changed helper (`sanitize_label`) that `writeln!(f, "{}", sanitize_label(l))`
calls from a `Display`/`Debug` `fmt` is reached by the same dispatch, one hop
up. `assert_eq!(\n    merge.to_string(),\n    "a b\n"\n)` never names `fmt` or the
helper, so name matching reported "no test is seen calling sanitize_label".

The helper-transfer chain already resolves the helper's unique caller (a helper
with a second caller declines, and a hop through a local macro carries reach
only). When a resolved hop's caller is a `Display`/`Debug` `fmt` owner, a test
that satisfies every link of Behavior items 1-6 for that `fmt` is related to the
helper as `helper_owner_call`, the same relation a test calling a tested
wrapper earns. It is judged separately from a direct call of the entry, so it
rides none of that route's cross-package bypasses: only an in-package test
qualifies.

This is reach only. The helper's result is not shown to be forwarded into the
pinned output, so the finding reads `propagation_unknown`
(`helper_result_not_forwarded`) instead of `weakly_exposed` with "no test is
seen calling", and never `exposed`. A type annotation must be bare or
prefixed only by `crate`, `self` or `super` (`other_crate::Merge` may be a
foreign type that shares the name), and a struct literal or tuple-struct
initializer (`let merge = other_crate::Merge { .. };`) names the local type
under the same prefix rule (bare, `crate`, `self` or `super`; #8999). A factory receiver without a type
annotation (`let merge = Merge::new(..)`) is typed only through that
unique-return rule (#8999); a `Result`/`Option` wrapper, another return
type, a chained `.unwrap()`, a missing or doubled declaration and a trait-only
constructor stay unrelated. The other trait's placeholder, a
different type and a type declared twice stay unrelated.

The route applies the direct route's entity-identity refusals to the `fmt`
caller's type: a `use other::Type as Merge` rename, a same-named type in the
test's module scope or an out-of-line parent module, and a shadowing trait all
refuse. Every hop from the helper up through the `fmt` caller must be a direct
call; a macro-argument hop anywhere on that path carries no formatting reach.
It is evaluated independently of a name-only call: an unrelated same-named
method call (`other.sanitize_label()`) in the test neither blocks nor
downgrades it.

Named limit: the route does not look at how `fmt` uses the helper beyond
provably dead code. A helper whose result is dropped (`let _ = sanitize_label(l);`)
still runs, and one called only in a conditional branch or loop body may run,
so both read as reached, which is right for reach. A helper whose only call in
`fmt`, or in any caller between it and `fmt`, sits in code a syntactic reading
proves never runs (a literal `if false` block, statements after a top-level
`return`; the same shapes as the live-code rule below) is not reached: formatting
never runs that call. This is judged on the whole line: a line holding any live
code, and a call with no recorded site, stay reached. The route credits reach
and nothing else: such a finding stays `propagation_unknown`, never `exposed`.
A hop through a local
`macro_rules!` identifier argument carries no formatting reach.

Live code only (#8999). A formatting call credits reach only when the test
can run it. A `to_string()` or formatting macro whose result is dropped
(`let _ = format!("{m}");`, `m.to_string();`) or that sits under an unknown
condition (`if cond { .. }`, a `const` flag, a possibly empty `for`) still
runs or may run, so it stays reached. The reader blanks, before any
dispatch check, the code a syntactic reading proves never runs: the block of a
literal `if false` / `while false` (an `else` branch stays live), the
statement under `#[cfg(any())]` or `#[cfg(false)]`, a free nested `fn` whose name
nothing else mentions (methods inside a local `impl`/`trait`/`mod` are called
implicitly or by the harness and stay live), a `let name = |..| ..;` closure whose binding is never
mentioned again (or is `_`), the statements (not the hoisted items) after a top-level `return`,
and the argument of a plain or `std::`/`core::`-rooted `stringify!(..)`, which only spells its
tokens as a string (#20090).
Shapes that do not match exactly stay live, so this only removes credit from
dead code. It applies to the direct route and the helper-entry route alike
because both go through `test_dispatches_to_fmt`.

Dead code in `fmt` itself (#8999). The same live-code reading judges the `fmt`
body. When the changed line is a line of the `Display`/`Debug` `fmt` body made
wholly of dead code (a literal `if false` block, a statement after a top-level
`return`, `#[cfg(any())]`), formatting a value of the impl's type does not run
it, so the direct route gives it no reach. The shapes are exactly those of the
live-code rule below, including a `let name = |..| ..;` closure never called and
a nested `fn` nothing mentions. A line with any live code on it (`if
false { a } else { b }` on one row), a blank or comment-only line, and a
changed line in an `else`, a loop, or under an unknown condition stay reached.
A name-only call of `fmt` is a separate signal and is unchanged. The judgment
only removes reach; it never raises a class.

Package scope (#8999). The helper-entry route is in-package only, with the same
rule as the plain inherent method entry: a member-package owner admits only a
test under its package prefix, and a root-package owner admits only a test
outside every member package (a dependent member's test that formats the
re-exported type is not credited). A same-named type with the same `Display`
impl in another package makes the formatted type declared twice, so no test
relates in either package.

Implicit dispatch is not reach for every test (#20090). An owner whose only
path to a test runs through a trait `fmt` impl (`Display::fmt` calling a
changed helper) is reached only through formatting. Such a test may supply the
oracle only when it can run that `fmt`: it names one of the impl self types
(or a workspace alias of one, `use path::Version as V;` or `type V =
path::Version;`, followed through alias chains), names any capitalized
identifier outside the standard prelude (a `const` or `static` such as `BIG`,
a glob-imported variant, a type path such as `Config::default()`, also as an
inline format argument `{BIG}`), names any `const` or `static` item declared
in the workspace (a lowercase `static big_one` too), calls an indexed function,
test helper or another test, or invokes an opaque macro. A same-file test that only formats a plain number names none of these
and calls nothing the workspace defines, so its assertion is not credited. A
generic or non-identifier self type, a non-`fmt` implicit method on the path,
or a `fmt` that is not a trait impl keeps the earlier behavior. The rule only
removes credit; it never raises a class.

Formatter-option branches (#20090). A block of the `fmt` body that runs only
when the caller set a formatter option (the `else` of `if f.width().is_none()`
or `f.precision().is_none()`; the `then` of `.is_some()`, `if let Some(w) =
f.width()`, `f.alternate()`, `f.sign_plus()`, `f.sign_minus()` or
`f.sign_aware_zero_pad()`; the `else` of `!f.alternate()`, where `f` is the
parameter typed `&mut Formatter`) is not run by a test whose format strings use
only plain placeholders (`{}`, `{name}`, `{0}`, `{:?}`) and whose called
workspace functions do the same. A changed line wholly inside such a block, and
a helper whose every call in the `fmt` body sits inside one, get no formatting
reach from that test. Any format spec (`{:20}`, `{:#}`, `{:.3}`, `{:w$}`), an
`else if` chain, a `match` or a combined guard keeps the reach. The rule only
removes reach; it never raises a class.

## Required Evidence

- Positive: Debug and Display via `format!`, `write!`, `println!`,
  `.to_string()`, inline `{err:#?}`, positional, named and width forms.
- Negative: wrong trait, unrelated type, unknown value type, `$` width,
  typed-after-macro, ambiguous impls, same-named type elsewhere, rebound
  macros, associated const/factory, inherent `to_string`, turbofish/closure
  comma argument shifts.
- Discriminator: Display and Debug impls of one type are told apart.
- Live code (#8999): positive for a dropped `let _ = format!(..)`, a dropped
  `m.to_string();`, an unknown condition, the `else` of a literal `if false`,
  a called closure and a called nested fn; negative for a literal `if false`
  or `while false` block, `#[cfg(any())]`, code after `return`, a never-called
  closure, a never-called nested fn and a `stringify!` argument (positive for
  formatting beside one, #20090), on the direct route and on the
  helper-entry route (`crates/ripr/tests/fmt_dispatch_live_reach.rs`).
- Dead code in `fmt` (#8999): negative for a changed line in a literal
  `if false` block or after a top-level `return` of `fmt`, and for a helper
  whose only call in `fmt` sits there; positive for the `else` of a literal
  `if false` and for an unknown condition (the controls that show the
  negatives are the filter, not a missing chain)
  (`crates/ripr/tests/fmt_body_dead_flow.rs`).
- Package scope (#8999): positive for the owner's own package test (root
  unit and integration tests, member tests); negative for a dependent member
  package's test of a root owner, the root package's test of a member owner,
  and a same-named twin type in an unrelated package
  (`crates/ripr/tests/fmt_helper_entry_package_scope.rs`).
- Helper entry (#8999): positive for `to_string()` in a multi-line
  `assert_eq!` on an annotated or struct-literal receiver; negative for an
  unproven factory receiver (positive for an indexed `Self`-returning inherent constructor), another type, the other trait, a doubly declared
  type, a path-qualified foreign annotation or initializer, a macro-argument hop, a test in a
  separate file (positive), a second caller of the helper, and a non-Display/Debug `fmt` entry.

## Non-Goals

- A variant imported by name (`use Error::DecodeError;` then
  `DecodeError(inner)`) is indistinguishable from the type by syntax and is
  a known limitation of the bare-name form and is not refused.

- Derived `Debug`, trait objects, generic dispatch, and values returned by
  calls whose type needs inference.

## Acceptance Examples

1. `let err = DecodeError::InvalidLastSymbol(1, b'0');` then
   `assert_eq!(format!("{:?}", err), "...")` relates the test to
   `impl Debug for DecodeError::fmt` as `direct_owner_call`.
2. The same test against `impl Display for DecodeError::fmt` relates nothing.
3. A second `DecodeError` declared elsewhere, or a local
   `macro_rules! format`, relates nothing.

## Test Mapping

- `crates/ripr/tests/display_error_text.rs`: the pinned error text (#5334) and
  the texts, functions and branches that do not count.
- `crates/ripr/tests/display_error_text_producers.rs`: the functions that may
  return the error, and values of other types that print the same text (#5334).
- `crates/ripr/tests/fmt_dispatch_live_reach.rs`: public-API controls for
  dropped, conditional and provably dead formatting calls.
- `crates/ripr/src/analysis/classify/related_tests/fmt_live/tests.rs`: the `tests`
  module, one test per dead-code shape and its live counterpart.
- `crates/ripr/tests/fmt_body_dead_flow.rs`: public-API controls for dead
  control flow inside the `fmt` body, direct and helper-entry routes.
- `crates/ripr/tests/fmt_implicit_dispatch_proximity.rs`: a same-file test
  that cannot run the `fmt` impl supplies no oracle; one that formats the type
  keeps its credit.
- `crates/ripr/tests/fmt_option_branch_reach.rs`: a width-only `fmt` branch
  is not reached by plain formatting and stays reached by `{:6}`.
- `crates/ripr/src/analysis/classify/related_tests/fmt_option_branch.rs`: the
  `tests` module, guard shapes and placeholder specs.
- `crates/ripr/tests/fmt_helper_entry_package_scope.rs`: multi-package
  workspaces for the in-package rule.
- `crates/ripr/tests/fmt_helper_entry_dispatch.rs`: public-API controls for
  the helper-entry route, asserting the rendered `propagation_unknown` class.
- `crates/ripr/src/analysis/classify/related_tests/fmt_dispatch/tests.rs`: the
  `tests` module, one test per Required Evidence bullet, plus the Display
  string pin tests.
- `crates/ripr/src/analysis/classify/propagation_witness/tests.rs`:
  `fmt_owner_tail_line_reads_only_a_write_into_the_formatter_parameter`.
- `fixtures/rust-verdict-corpus` case `spec0236-seam-boundary-via-display-impl`
  (helper `suffix` called only by `Display::fmt`; verdict `gap` -> `limited`,
  inside its acceptable set).
- `fixtures/rust-verdict-corpus` case `idiom-display-string-pin` (runtime
  truth `discriminated`, verdict `credited`).
- `crates/ripr/tests/fmt_helper_binding_reach.rs`: public-API controls for the
  helper-built value (let binding, `to_string()`, format argument), its
  refusals, the change inside `fmt` that stays unrelated, the absent
  display-string pin, the reach-only rule below `fmt` (effect observer,
  shared literal on a deleted or modified write, false `contains`, names the
  test only spells, two changed owners), and the closed rule (a finding with a
  struct-literal test, a direct call or a same-file unit test reads as without
  the helper test).

- `crates/ripr/tests/distinct_text.rs`: the credited checks and lines of #22858, and
  the ones that stay open because the check may not run, the text has another
  source or the line changes more than the text.

## Implementation Mapping

- `crates/ripr/src/analysis/classify/display_text_flow.rs`:
  `evaluate_display_text_flow` (#5334); `display_text_flow/raised.rs` reads the
  call and its error type, `display_text_flow/names.rs` follows names to their
  declarations.
- `crates/ripr/src/analysis/classify/related_tests/fmt_live.rs`: `live_body`,
  `line_is_dead`, `calls_only_in_dead_code`.
- `crates/ripr/src/analysis/classify/related_tests/fmt_dispatch.rs`:
  `FmtContext`, `test_dispatches_to_fmt`, `macro_dispatch`, `args_dispatch`,
  `expr_has_type`.
- `crates/ripr/src/analysis/classify/related_tests.rs`: `fmt_entry_hops` and
  `dispatches_to_helper_fmt_entry` (helper-entry route) and the candidate
  prefilter for a hop whose caller is a `fmt` owner.
- `crates/ripr/src/analysis/classify/related_tests.rs`: candidate prefilter,
  `calls_owner` and `owner_call_relation_reason` wiring.
- `crates/ripr/src/analysis/classify/related_tests/fmt_dispatch.rs`:
  `assertion_pins_display_string`.
- `crates/ripr/src/analysis/classify/transitive_reach.rs`:
  `fmt_only_dispatch_types`, `with_type_aliases`, `with_value_item_names`,
  `names_capitalized_item` and
  `OwnerReach::fmt_dispatch_may_run`.
- `crates/ripr/src/analysis/classify/related_tests/fmt_option_branch.rs`:
  `line_needs_format_option`, `calls_only_under_format_option`,
  `formats_without_options`; wired in `related_tests.rs` through
  `test_sets_no_format_option`.
- `crates/ripr/src/analysis/classify/propagation_witness.rs`:
  `format_tail_witness` reads the `write!(f, ..)` tail of a `fmt` owner.
- `crates/ripr/src/analysis/classifier/evidence.rs`: admits the Display
  string pin through the owner-return-pin closure for a `fmt_write_owner_tail`
  witness.
- `crates/ripr/src/analysis/classify/reveal.rs`: a `fmt` owner skips the
  same-name import defeat.
- `crates/ripr/src/analysis/classify/related_tests/fmt_dispatch/helper_value.rs`:
  the declared return type and import identity of a test-side helper, over
  `related_tests/module_helper.rs` for which `fn` a bare call means.
- `crates/ripr/src/analysis/classifier.rs`: the closed rule, comparing the
  reading with the helper typing off before any finding takes it.
- `crates/ripr/src/analysis/classify/distinct_text.rs`: `evaluate_distinct_text`, with
  the checks of a test in `distinct_text/expected.rs` and the other sources of a
  text in `distinct_text/sources.rs`.

## Metrics

- `unit_test_pass_rate`: the fmt dispatch tests are required Rust tests.
