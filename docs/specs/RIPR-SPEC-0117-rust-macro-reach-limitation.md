# RIPR-SPEC-0117: Rust Macro-Reach Limitation

Status: accepted

Owner: product / swarm

Created: 2026-06-18

Linked issues:

- [#1292](https://github.com/EffortlessMetrics/ripr-swarm/issues/1292)
- [#7071](https://github.com/EffortlessMetrics/ripr-swarm/issues/7071) (proximity-only weak reach)
- [#7542](https://github.com/EffortlessMetrics/ripr-swarm/issues/7542) (weak direct test beside a macro witness)

Linked PRs:

- This PR

Support-tier impact:

- No tier change. `docs/status/SUPPORT_TIERS.md` remains unchanged. This spec
  adds one additive `static_limit_kind` value, `rust_macro_reach_unresolved`,
  and one additive `stop_reasons` value, `macro_reach_unresolved`.
- Classification stays `no_static_path` (or `weakly_exposed` on the
  proximity-only or mixed weak-direct path below). This is a named limitation, not a
  coverage claim, test relation, repair packet, release-readiness claim, or
  macro-expansion engine.
- No `schema_version` bump is required because `static_limit_kind` and
  `stop_reasons` already exist as additive optional finding metadata.

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`.
- Register the new stop reason in `policy/output_contracts.txt`.
- Update `docs/OUTPUT_SCHEMA.md` and `.ripr/traceability.toml`.
- No new crates, dependencies, binaries, workflow permissions, process
  execution, runtime macro expansion, rustc driver integration, or LSP surface.

## Problem

RIPR-SPEC-0114 names bounded Rust helper-call chains when a test calls an entry
point that lexically reaches the changed owner. It intentionally stops at
macros. In real Rust repos, tests and public entry points often route through
`macro_rules!` helpers. Today that can leave a first-run user with bare
`no_static_path`, even though RIPR saw a plausible entry path and the unresolved
edge is specifically a macro boundary.

The honest first-run behavior is to name that boundary without pretending the
macro was expanded:

```text
no_static_path + static_limit_kind: rust_macro_reach_unresolved
```

When the only witness is an opaque property macro (`proptest!`, `quickcheck!`)
that lexically mentions the owner, the class is `static_unknown` with the same
`static_limit_kind` (#11544): unresolved macro reach is not ruled-out reach.
A `macro_rules!` of the same file that hands its input to `proptest!` or
`quickcheck!`, such as indexmap's `quickcheck_limit!`, is read the same way
(#21352). The definition in scope at the invocation decides, by the arm the
input matches; when more than one may match, each must hand the input on. An
arm hands it on when every fragment it matches (`$n:ident` as much as
`$($c:tt)*`) is used inside the property macro, and that macro is under no
`cfg`, in no attribute and in no other macro's input, such as `stringify!`. An
invocation that a `cfg` may remove from the test build is not read this way. It
names the limit only; no test and no credit comes from it.

## Behavior

### Trigger condition

After direct related-test classification returns `no_static_path` with no
related tests (or `weakly_exposed` with only proximity relations; see
"Proximity-only weak reach" below), the Rust adapter checks the RIPR-SPEC-0114
bounded transitive witness first. If it finds no lexical path, it may emit the
macro-reach limitation when all of these are true:

1. A test calls a non-owner Rust entry symbol, or directly invokes a macro.
2. A bounded BFS from that entry symbol reaches a production function that
   invokes a macro, or the test directly invokes the macro.
3. A same-repo `macro_rules!` definition with that macro name is visible in the
   indexed source.
4. That macro definition lexically mentions the changed owner name as an
   identifier.

The mixed weak-direct route below reuses these macro-witness conditions with
its own eligibility. It searches only macros and does not require the lexical
transitive search to fail.

### When found

Set `Finding.static_limit_kind = Some(StaticLimitKind::RustMacroReachUnresolved)`.
Push `StopReason::MacroReachUnresolved` to `Finding.stop_reasons`.
Push an honest limitation message and a concrete witness pointer into
`Finding.evidence`.

The witness pointer names:

- the witnessing test file and line;
- the entry symbol the test called;
- the macro invocation site;
- the macro name.

The pointer uses candidate language:

```text
The macro path may lead here. Inspect it to judge whether this change is observed.
```

### When not found

Leave the finding exactly as before. Do not emit the limitation merely because a
test file contains an unrelated macro, an external macro is invoked, or a macro
definition does not mention the changed owner name.

### Test generators (#6649)

A test written through a same-file `macro_rules!` generator has no indexed
body, so condition 1 has no test to start from. When no indexed test yields a
macro edge, the witness falls back to an invocation of a generator. Every
condition below must hold; any doubt keeps the gap:

1. The generator has a single `macro_rules!` definition in the index, with
   exactly one arm, whose body lexically mentions the owner. With several arms
   ripr cannot tell which one an invocation selects. The arm's transcriber
   carries `#[test]` at its own top level, outside any `$(...)` repetition or
   nested block, is followed by a literal `fn` item, and names no `cfg`,
   `cfg_attr`, `ignore` or nested `macro_rules`: each can leave an invocation
   with no running test. No attribute in the transcriber may contain a `$`
   fragment (`#[$m]`, `$(#[$m])*`), and no `$` fragment may precede the
   `#[test]` (`$($p)*`, `# $a`), sit between the test's name and its body
   brace (`fn $n() $b`), or open its body (`{ $($t)* .. }`): each would let
   the call site pass `ignore` or a cfg.
2. The invocation is in the definition's file, below it and inside the block
   that holds the definition (`macro_rules!` is textually scoped; a
   `#[macro_use]` module that widens the scope is not followed), and outside
   any macro body. Body exclusion is by whole
   line, so an invocation sharing a line with a body's first or last line is
   skipped too.
3. At the invocation's byte offset every enclosing block opens a `mod`: Rust
   registers no test for an item nested in a function, impl or other block.
   An invocation inside any parentheses or brackets (`stringify!(case!(x))`)
   is a token, not an item, and is skipped. An invocation written with
   whitespace before `!` is not found, which keeps the gap.
4. Neither the invocation's leading attributes nor any enclosing `mod`
   header carries a cfg other than `cfg(test)`, and none carries
   `cfg_attr`. Any inner attribute (`#![..]`) in the file with a cfg other
   than `cfg(test)` withholds every generator witness in that file; a crate
   root's `#![cfg_attr(docsrs, ..)]` does too, which costs only the witness.

The scan masks comments and strings first, so a commented-out invocation or a
`#[test]` inside a string does not count. The witness names the test only
when the transcriber fixes its name: `fn fixed()` gives `fixed`, and
`fn $name()` gives the invocation's first identifier argument when `$name:ident`
is the matcher's first fragment and that argument is a plain identifier. In
every other shape it names "the test from `name!`" rather than publish a name
it could not read. It gives the invocation line and the definition line, and
says the test "is generated by" the macro. It sets the same `RustMacroReachUnresolved`
kind and stop reason, and adds no related test and no credit. Bounded
same-file expansion that credits these tests is #6720's work; this fallback
names the limit for single-arm shapes that expansion refuses (closure
arguments, literal-token matchers).
A generator that expansion accepts yields an ordinary related test, and its
assertions are credited by the ordinary rules, including an assertion inside
a closure or nested `fn` the generated body always calls (RIPR-SPEC-0229).

### Proximity-only weak reach (#7071)

A `weakly_exposed` finding faces the same unresolved negative when its reach is
`weak` and every related test is proximity-only (`same_test_file`,
`same_module` or `weak_token_substring`): no test is seen calling the owner,
only sharing its file or a name token. For that finding the Rust adapter runs
the RIPR-SPEC-0114 transitive witness, then this macro witness, and names the
first one found as above. The witness walks match names, as they do for
`no_static_path`, so a same-named function elsewhere can name the limit; that
costs a reported gap and never adds credit. Withheld dependent files are
searched as for `no_static_path`, without the over-limit disclosure. The class
stays `weakly_exposed`. The recommended next step names the witnessing test and
entry symbol and says the limitation does not establish a missing test; the
gap's missing-discriminator lines are dropped, and human output offers no
test-writing route. Direct reach remains established when a test calls the
owner; the separate mixed weak-direct rule below can still name an independent
unresolved macro path. The subprocess-binary and property-macro limits stay
`no_static_path`-only.

#### Which proximity-test macros leave reach undecided (#20861)

Reach for an owner that only proximity tests relate to is `no` only when no
proximity test invokes a macro that might expand to a call of the owner. The
assertion, formatting and panic macros already listed are read as calling
nothing. So are the compiler built-ins that expand to a literal (`cfg!`,
`line!`, `column!`, `file!`, `module_path!`, `option_env!`,
`include_bytes!`), but only as a bare name the workspace does not rebind. A
user `macro_rules! cfg` may build the owner's call with `paste!`, and a
path-qualified call (`my::cfg!`) may name a user macro; either keeps reach
`weak`. The name and path come from rust-analyzer's lexer, not from the bytes
before the `!`: `écfg!` and `a·cfg!` are other identifiers, `r#cfg!` is a raw
name that matches no listed built-in, and a comment or an invisible mark after
`::` still leaves the call path-qualified. Each keeps reach `weak` (#20997
review). The other readers of test-body macros keep the shorter list, so they
still treat the seven built-ins as unread.

Known limit: the older names (`dbg!`, `env!`, `matches!` and the rest) are
still read without the rebinding check. The shared rebinding scan counts
`use alloc::{format, ..}` as a binding. Applying it to the older names moved
six `no_std` bytesize verdict-corpus rows from `no_static_path` to
`weakly_exposed`, with no user macro involved.

A macro whose whole definition ripr can read also leaves reach at `no` when
nothing in it can hide a call (#17339, #21279). The definition may be in the
test's own file, or be the workspace's own macro in scope there through
`#[macro_use]`, an earlier definition in a parent module, or a crate-path
import. Its body may use only macros read as calling nothing and other macros
closed in the same way. A macro that builds names, emits an attribute, takes a
macro name as input, has two definitions, or is reached through a path keeps
reach `weak`. A `#[cfg(..)]` definition in another file may be compiled out, so
it counts only when no file from the test up to the crate root imports that
name or a glob from another crate; `core`, `alloc` and `std` globs bring no
user macro. A body that names the owner is a macro witness, as before.

#### `infection_unknown` with an owner-named test (#11481)

The same trigger also admits an `infection_unknown` finding with `weak` reach
whose related tests are all proximity-only or `owner_named_test` (a test
related only by naming the owner; it never has to call it). Any set that also
holds a non-proximity relation (`import_path_affinity`,
`fixture_owner_affinity`, a direct or helper owner call) stays unlimited.

A `weakly_exposed` finding with an owner-named test is admitted too, but only a
test that does not name the owner can be its witness. While only owner-named
tests reach the owner, the gap is about their weak assertions and stays
(`a_weakly_exposed_owner_named_weak_assertion_keeps_its_gap_while_proximity_is_limited`).
Once another test reaches it, that test may already check the change, so the
finding names the limit instead of a gap, whichever test sorts first
(`the_reading_does_not_depend_on_which_reaching_test_sorts_first`). Often the
owner-named test only shares a word with the owner (`read`, `walk`) and never
runs it. Without a witness the finding is unchanged. A `reachable_unrevealed`
finding with an owner-named test stays unlimited.

This revises the earlier #11481 decision to admit no `weakly_exposed`
owner-named test: ripr's own code supplied the mislabeled gaps that decision
asked for (#14116). The witness walk is name-only, so a same-named function in
another module can name the limit; the finding stays advisory.

### Weak direct test beside a macro witness (#7542)

A weak direct oracle must not erase a possible test path behind a macro. The
adapter searches the existing macro witness when all of these hold:

- Classification is `weakly_exposed` and no producer has already named a limit.
- Reach is `yes`, but discrimination is not `yes`.
- An admitted related-test oracle row has `direct_owner_call`; an examined
  `assertion_not_observing` miss is evidence only and does not admit this rule.

This route searches only the macro witness. It does not broaden the
transitive-first proximity rule to ordinary lexical helper paths. Diff-scope
index narrowing widens for the same predicate, so a withheld dependent test
can supply the candidate macro witness. Repo analysis uses the shared rule.

If the dependent caller closure exceeds the search threshold and the main index
supplies no macro witness, use the existing `rust_transitive_reach_unresolved`
unsearched-route disclosure. Keep direct reach, all stages, classification and
related rows; withhold canonical gap/repair advice and missing discriminators.
The next step names the unsearched dependent files and how to raise the bounded
search limit. It names no test or macro witness from files that were skipped.
A concrete macro witness in the main index keeps its named macro limitation;
the generic unsearched detail must not overwrite it. Existing no-path and
proximity precedence remains unchanged.

If the witness exists, retain every RIPR stage, classification and related-test
row. Name the existing macro limit and concrete witness; add no reach or oracle
credit. Use the existing limitation next step, clear unsupported missing gap
advice and missing discriminators, and withhold canonical repair/verify/receipt
routes through the existing typed-limit policy. The macro scan does not establish
that the witness has a stronger assertion or observes this change; it only names
the unresolved path to inspect.

A confirmed discriminator remains outside this rule even if weak infection or
propagation leaves the overall class `weakly_exposed`. Weak direct tests without
a valid macro witness keep their previous result when the search completed.
Unrelated, absent, ambiguous
or uninvoked macros supply no witness.

### Fail-closed boundaries

- Never change classification from `no_static_path`, or from `weakly_exposed`
  for a proximity-only or mixed weak-direct finding.
- Never add the witness to `related_tests`.
- Never claim the test reaches, covers, tests, or exercises the changed owner.
- Only same-repo `macro_rules!` definitions are considered.
- The macro definition scan is lexical owner-name matching only; it is not macro
  expansion, type resolution, hygiene, trait dispatch, visibility analysis, or
  rustc integration.
- If the macro definition is absent, ambiguous, generated, external, or does not
  lexically mention the owner, do not emit this limitation.
- RIPR-SPEC-0119 refines direct test-body macro witnesses to
  `rust_macro_wrapped_test_call_unresolved`; production-entry macro boundaries
  keep `rust_macro_reach_unresolved`.

## Same-File Test Generators

A test file can define a `macro_rules!` whose transcriber emits `#[test] fn`
and invoke it once per case. Those tests are real, but the parser sees only
opaque token trees, so they were never indexed and the code they call read as
unreached: `ungripped` in repo exposure and `no_static_path` in diff mode,
a false gap when the tests catch the mutant (#5334).

ripr indexes such a test when the generator fits one bounded shape, and
otherwise indexes nothing for it:

- the definition is the only `macro_rules!` of that name in the file, sits
  directly in the file or an inline module, and precedes the invocation, which
  sits at item position in the same scope or a nested one; neither the
  definition nor the invocation carries an attribute or sits under a cfg'd
  module or file;
- every arm up to the selected one has a matcher of comma-separated
  `$name:fragment` metavariables only; the selected arm is the first whose
  metavariable count matches the invocation's top-level arguments, and an
  `ident`, `literal`, `block` or `tt` argument must have that shape;
- the selected transcriber contains `#[test]` and no call to another macro
  defined in the file, and no argument invokes one; its only repetition is
  the table form below;
- no `use` in the file imports the generator's name (rustc rejects that
  invocation as ambiguous), and the expansion carries no `cfg` other than
  `cfg(test)` and no `cfg_attr`.

An indexed generated test borrows the name scopes of its invocation site
unless it can rebind a name there. Besides a `use` or item in the expanded
body, any attribute on the generated `fn` other than a built-in test harness
or a body-preserving built-in (`ignore`, `should_panic`, `cfg`, lint levels,
`doc`, `inline`, `track_caller`, `must_use`, `deprecated`, `rustfmt::skip`,
rstest `case`, `serial`) may be an attribute macro that rewrites the body, so
such a test borrows no invocation scopes (#12857). Only the attribute's path
is read for this, so a `#[doc = "..."]` string with an unmatched `(` keeps
the credit, while an attribute whose path cannot be read withholds it.

An explicit import at the invocation site that binds the name of an exempt
std expression macro (`use other::assert_eq;`) also withholds the scopes
(#12852), except an import of std's own item: a `std::` path that ends in
the bound name (`use std::panic;`, `use std::fmt::write;`). That exception
holds only while `std` names the real crate, so a `no_std` attribute, a local
module, rename, `extern crate .. as` or `use` leaf binding `std`, or a macro
token `std` anywhere but as a path root (a macro argument can become a
binding), anywhere in the file, or a glob import in the importing scope, keeps
the refusal (#12876). `core` and `alloc` paths stay refused, because a Cargo
dependency renamed to either can stand in for that path unseen, and a
crate-root rebinding in another file is not seen.

A call through a renaming import is the call of the imported function only
when the alias names one item and its path settles on one indexed function
(#14558). `use crate::pricing::owner as dt;` in the test or in the module
(or file root) that directly holds the test, with a single binding of `dt`
there and no local binding, item, block-scoped item or `cfg`-gated import of
it anywhere in the test, makes each bare `dt(..)` read as
`crate::pricing::owner(..)` when the index is built, provided call identity
settles that spelled path on one function: the path names the module that
declares a function of that name, from that function's own crate, through
`crate::`, `self::`, `super::`, the package's own crate name, inline modules
or file modules, no same-named definition ripr could not place competes
for it, and every same-named free function of the package sits in that same
crate target (a `main.rs` twin of a library function keeps the earlier
reading). The call then observes the same input and oracle as the spelled
path. A path that settles on nothing keeps the earlier reading, where a
renaming import never becomes the owner: a re-export module (by glob or by
name), a dependency's function, a module ripr does not index, and a flat bin
root's sibling file, which call identity does not place. An unsettled
spelled path is credited by name; the alias does not borrow that reading.
Examples: `crate::pricing::owner as dt` credits a changed `pricing::owner`;
`crate::other::owner as dt` does not, nor does a sibling inline module's
same-named function, `crate::facade::owner as dt` through `pub use`, or
`extdep::owner as dt`; `let dt = |x| ..;` in the test, or a second import of
`dt`, keeps the earlier reading. A test is rewritten whole or not at all:
when any alias it calls does not settle, every call in it keeps its
spelling. Only a bare `dt(..)` is rewritten, never `x.dt(..)`, `m::dt(..)`,
`dt!(..)` or a declaration `fn dt`, and a path whose first segment (other
than `crate`, `self` or `super`) a local item, import or binding inside the
test could capture is refused, because the rewritten path would resolve
there differently from the import. Known limits: an alias imported at the
file root and called from an inline test module is not read; an item or
binding of the alias name that only a macro expansion introduces is not
seen; evidence text quotes the rewritten call
(`assert_eq!(crate::pricing::owner(100), 90)`) where the source spells
`dt(100)`.

A call `Alias::owner(..)` through a renaming import of the owner's type (#19634)
is read the same way, positively and only for a plain `pub` inherent
associated function that takes no `self`, in an `impl` that names its type
without a path: `use demo::C as D;` in the test or in the module (or
file root) that directly holds it makes `D::check(10)` the call of the
spelled path `demo::C::check(10)`, credited when that spelling is, so
it keeps the credit when the test file also declares a same-named `fn check`
(a free function, a method of an unrelated type, or its own `impl C`). The
path's last segment must be the owner's impl type and the rest must settle on
the owner's module from the owner's crate, through the package's own crate
name (or `crate::` from a unit test of the same crate target). Every call of
the owner's name in the test must be such an alias call, so an assertion
cannot pin a bare, method or other-path call that an alias call would lend
reach to. The alias reads nothing when it is bound twice, or by a local item,
module, `let`, generic parameter or block-scoped item; when the import sits in
a nested block, a nested function, a macro argument or another function, has
any attribute, or is a glob, `self` rename, `::`-led or alias-of-alias path;
when a glob import, `mod`, item or import of the path's first segment is in
scope; when a same-named twin impl of the type sits in the same module; when
the type is reached through a `type` alias or a re-export the spelled path
does not settle; or when the test file defines a macro, invokes an
item-position macro or `include!`, or remaps a module with `#[path]`. A
macro's expansion may rebind the alias unseen, so the test is read only when
every macro call in it, parsed from its syntax tree (spacing or a comment
before `!` included), is a bare single-segment call of an allow-list of std
macros that declare nothing into the caller's scope (`assert`, `assert_eq`,
`assert_ne`, the `debug_assert` family, `dbg`, `print`/`println`,
`eprint`/`eprintln`, `format`, `matches`, `panic`, `todo`, `unimplemented`,
`unreachable`, `vec`, `write`, `writeln`), its tokens hold no `use` or item
keyword and no nested call of another macro, the body defines no macro (a
doc example may), every attribute inside the test body is a lint level (attributes on the test function itself, such as
`#[test]`, are not read), and no allow-listed name may be rebound where the
test calls it: a macro definition or an import of that name, a macro called in item
position (it may expand to such a definition), an attributed
`extern crate`, or a glob import from a crate other than `std`, `core`,
`alloc`, the crate itself or the alias's crate, in the test file or a
non-integration-test file of the owner's or the test's package, withholds the
credit. A private or restricted owner (invisible at the call, where a trait's
same-named function in scope wins), an `impl crate::model::C` (whose block's
module is not its type's), and an owner whose `fn`, `impl`, enclosing inline
module or file carries a `cfg` or `cfg_attr` (outer or inner, such as
`impl C { #![cfg(..)] .. }`; a raw `#[r#cfg(..)]` anywhere in the owner's
package withholds too), or whose `impl` is not a
module-level item (in a function body or a `const _` block), also read
nothing: a build may compile that impl out, and a trait's same-named function
then runs. The whole module chain from the owner's file up to its package's
`src/lib.rs` is read: every `mod x;` declaration and enclosing inline module
on the way must be the only module of its name in its parent and carry no
`cfg`/`cfg_attr`, no file on the way may carry an inner `cfg`/`cfg_attr`, and
a chain that cannot be followed uniquely (two `mod api` alternatives under
opposite `cfg`s, a `#[path]` remap, a custom `[lib]` root or a binary module)
withholds the credit. A trait
impl or trait default owner, a method called with method syntax, a
method taking `self`, a test that holds a nested function (an assertion in
one is not credited by a direct call, so settling the call would only lower
the reading) and a turbofish call keep the earlier reading.

A generator that is a table, itoa's `test! { name(value, expected) ... }`
(#6925), is the one repetition shape: the whole matcher is
`$( row ) sep? *` (or `+`), where a row is `$name:ident`, `literal`, `tt`
or `block` variables, literal `,`, `;`, `:` or `=>` tokens, and delimited groups of
comma-separated metavariables (an `expr` outside a group needs a `,`, `;` or
`=>` after it, as rustc requires, or the row separator); the transcriber is exactly one
separator-free `$( body )*` over those variables. The invocation must split
into rows with nothing left over, and every fragment must fit as for a plain
arm. The repetition may be followed by one optional trailing separator,
`$(,)?` or `$(;)?` (#20304): the invocation may then end in that one token.
A token more than that, a different token, or another ending such as `$(,)*`
index nothing. Each row becomes one expansion of the body, so a table of ten rows
indexes ten tests, up to 512 rows and 128 KiB of expansion text per
invocation; a larger table indexes nothing. A token tree keeps `=>` as two
puncts, so it matches only an `=` immediately followed by `>` and not the tail
of a longer punct (`==>`, `..=>`), while a punct directly followed by another
is never bound as one `tt` row element, and a literal `:` is never matched against half of a `::`, in the matcher or in
the invocation (`::` is one token to rustc, so `:` and `: :` do not match it,
and a matcher `::` is refused whole). An arrow-row table is indexed only when each substituted row (written in the transcriber or supplied by a bound `tt`) parses as exactly one top-level `#[test] fn`: no other attribute, generics, `where` clause, return type or parameters, and no sibling item such as a macro invocation beside it, and a body whose statements are all unqualified `assert!`, `assert_eq!`, `assert_ne!` or their `debug_` forms, with no macro call nested in an argument. A row that declares a `mod`, `use`, `let`, `static`, `const`, item keyword, `for`, `match`, a closure `|` or a second `fn` is refused too, because the registered test keeps
no lexical scope and could call a different function of the same name (#9967). That scan skips the content of string, raw string, byte string and C string literals, which is data: `"ABCD!"` invokes no macro and `"let it"` binds nothing, so a row that passes such a string is still indexed, while a macro call, scope word or `|` beside the string is still refused (#18979). Full macro name resolution is not modeled. The existing context-ambiguity, generated-test refusal and macro-binding checks detect recognized rebinding of an admitted assertion name and withhold oracle credit; they do not establish complete macro resolution or remove the remaining legacy generated-test scope limits tracked in #9967. Any other
row layout (`=>` as the repetition separator, nested repetition, a trailing
separator the matcher does not take, a leftover token, a group of the wrong arity) indexes nothing. An
invocation that ends in a `,` the matcher does not take, or lacks the one the
matcher requires, indexes nothing, because rustc would match a different arm. A
row group may not end in one:
`edge(10,)` does not fit `($v:expr)`.

A plain arm may put one literal label before a variable (#21249): axum's
`test!(root, uri = "/", expected = Some(""),)` fits `($name:ident, uri =
$uri:literal, expected = $expected:expr,)`. A label is one identifier followed
by `=` or `:`. An argument with another label, or with none, does not fit the
arm, and a comment beside the label or a joined sign (`==`, `=>`, `::`) indexes
nothing. A comma that ends the matcher must then end the invocation, one the
matcher does not end with must not, and `$(,)?` or `$(,)*` takes either.

A generated body may hold a closure whose parameter it only calls methods on
(#21380): `.map(|uri| uri.to_string())` hides no call. Any other name bound
outside a `let` keeps the test from borrowing the names in scope at the
invocation, so its calls relate by name alone, as before. A test whose every
mention of the function is such a local (`for gate in ..`) does not call it, as
in a hand-written test.

A one-row matcher is the table row without the repetition (#18064), heck's
`($t:ident : $s1:expr => $s2:expr)` invoked as `t!(test1: "CamelCase" =>
"camel-case");`: `$name:fragment` variables with exactly one literal `,`, `;`,
`:` or `=>` between each pair and at least one that is not a comma (a
comma-only matcher is the plain arm above). It is read with the table row's
rules, an `expr` directly followed by `:` is refused, and its last `expr` takes
the rest of the invocation, which must be exactly that one row with no
top-level `;` or `,` left in it. Its transcriber is the
plain body, substituted once, and it keeps the arrow-row refusals: the
expansion must be exactly one assertion-only `#[test] fn` that declares no
scope word. A leading, trailing or doubled separator, a group, any other
literal token, or an invocation that does not split exactly indexes nothing
for the whole generator rather than trying a later arm.

Every generated test is also refused when a non-test `fn` of the file (other
than a file-root item) could shadow a name its expansion calls (#9967). An
`impl` or `trait` member shadows only a path call of its name
(`Probe::gate(..)`), because a bare-name call never resolves to one, and a
method-call name (`$s1.shout()`) is not a call of a free `fn` at all
(#18064).

Each metavariable is replaced by its argument's source text and `$crate` by
`crate`; an `expr` or `literal` argument of more than one element (`-1`) is
wrapped in parentheses. Substitution is textual and ignores hygiene, so a
block or expression argument can name a binding the transcriber declares;
such a test reads as its unhygienic text does. The expansion is
parsed by the ordinary file-fact producer, and each `#[test]` function becomes
a test of the invoking file with every line pinned to the invocation.
Assertion admission (RIPR-SPEC-0197 owner pins and equality admission) runs
over the expansion text with the same rules as a hand-written test, so a
deferred or escaping assertion inside the transcriber is refused exactly as it
would be written by hand.

### Generators Defined In Another File (#6925)

A generator can sit in a different file of the same crate, such as
`tests/support/mod.rs`, and reach the invoking file through Rust's textual
macro scope. ripr resolves exactly two routes and splices the definitions
into the invoking file before its first item, so every check above (unique
name, precedes the invocation, no `use` of the name, no local macro in the
body) applies to them unchanged:

- the invoking file declares `#[macro_use] mod name;` at the top level, and
  `name`'s file (or its own `#[macro_use]` modules) defines the macro;
- the invoking file is a child module `mod name;` of a parent that defines
  the macro, or imports it with `#[macro_use]`, before that declaration.

The definitions are hoisted ahead of the file's first item. A `#[macro_use]
mod` declared after the first generator call is not imported. A program rustc
accepts never invokes a macro before the `mod` that brings it into scope, and a
second definition of the same name anywhere in the file makes the name
ambiguous and indexes nothing. A definition containing a token that spans
lines (a multi-line string literal) is left out, a file that does not parse
cleanly resolves nothing, and only a file that spells `name!` for a macro whose
definition mentions `test` is resolved at all. `build.rs`, `main.rs`,
`lib.rs` and a file directly in `src/bin/` (including `src/bin/build.rs`, a
binary under an explicit `[[bin]]` name rather than a build script) are crate roots (#10298). Parents are followed up to four modules, and
`#[macro_use]` modules down to about four.

A text precheck may avoid the generator-call parse only when it cannot hide
a call established by the parser. Identifier boundaries, Unicode whitespace,
comments between the name and `!`, raw names (including overlapping text in
token trees), and qualified paths must retain the parser route. Inert spellings
may still cause a parse; the parser and existing resolver decide whether any
definition is imported. This optimization preserves the complete imported
definitions, import names and blanked path ranges, including grouped imports.
The parser owner already skips sources without a generator-name substring;
the visibility precheck additionally rejects incidental identifier hits.
Performance comparisons retain that existing substring gate in the reference
and distinguish absent names, incidental hits and real calls on identical inputs.

A module resolves only to one file: `name.rs` or `name/mod.rs` under the
declaring file's anchor (a crate root, `mod.rs`, or a file directly in
`tests`, `benches`, `examples` or `src/bin` has its children beside it; any other file
has them under `<stem>/`; a file in a root directory is tried under both
when some module declares it, and only beside itself when it is its own crate
root).
Nothing is resolved, and the invocation indexes nothing, when the
declaration has a `#[path]` or any attribute other than `macro_use`,
`cfg(test)`, `allow`, `warn`, `deny` or `doc`; when zero or several files
match; when the child has no single declaring parent (two test crates
declaring the same `mod cases;`); when a macro defined in the module is
declared after the `mod` that would have to see it; when the chain is more
than about four modules; or when the imported text exceeds 64 KiB. Renamed
and glob `use` imports, `include!`, and generators in another crate
are not followed.

A third route names the generator by path (#10298). The file spells an
attribute-free `use crate::name;` (or a group `use crate::{a, b};` of plain
names, each resolved on its own) at the top level, and in the file's crate
(the crate root its `mod` declarations lead up to: `lib.rs`, `main.rs`,
`build.rs`, a file directly in `tests`, `benches`, `examples` or `src/bin`,
or a target its package manifest names with `path`, that no other file declares, plainly or with an attribute, and that no
`#[path]` value elsewhere names once its escapes are decoded (its last
component after `/` or `\`, compared without ASCII case); a value that
does not decode, or a macro fragment in its place, may name any file. Two
declarers or a `#[path]` one, under any module name, leave the crate unknown) exactly one macro of that name exists and it carries a
plain `#[macro_export]` (only `doc`, `allow`, `warn` or `deny` besides it).
ripr hoists that definition like the others and blanks the `use` so the
expander does not read the import as a second source of the name. In a group
only the hoisted members are blanked, so `use crate::{NOTE, table};` keeps
`NOTE`. A group with a renamed, nested, glob, `self`, `super` or repeated
member, an empty group, or a `pub` group is not a plain import and resolves
nothing. The route also indexes nothing when a second macro of the name, exported or not, exists
anywhere in the crate; when the macro is not exported; when `macro_export` is
spelled anywhere the scope cannot list as a top-level plain export (inside a
module or function, behind a `cfg`, with arguments, in a macro body); or when
a file that could belong to the crate has no known crate root; when the
sole definition sits in a module that is `cfg`'d, `#[path]`'d or not declared
at all; or when any `name!` call is not directly at the file's top level (a
`use` is not visible in a child module).

A top-level `crate::name!` call needs no `use` (#10298). The same single
exported definition is hoisted and the `crate::` prefix is blanked so the call
reads as the textual one. A bare `name!` call with no `use` still indexes
nothing, since a glob import or an extern-crate macro could be the one
rustc resolves; so does a file that defines `name` itself. A `crate::name!`
nested in a module or function, and any other path (`self::`, `other::`,
`crate::a::name!`), is not read.

This is not macro expansion in general. Repetition other than the table form,
generators reached by anything but the routes above, and procedural macros stay
unindexed, and reach through them keeps the limitations above. A generated test whose
transcriber calls a helper macro from another file is indexed for reach, but
an assertion inside that helper is refused like any untrusted macro.

## Literal Tests In A Pass-Through Item Macro

A test file can also wrap hand-written tests in a same-file macro that only
re-emits its input (`suite! { #[test] fn a() { .. } }`). An arbitrary
item-position macro may drop, rename, gate or wrap its input, so ripr reads the
invocation's own tokens as source only when the macro is provably the identity
(#8999 item 5):

- the macro is defined once in the file, directly in the file or an inline
  module, before the invocation and in an enclosing scope, with no `use` of its
  name and no cfg on the definition or any enclosing module;
- the definition has exactly one arm, matcher `$($x:tt)*` or `$($x:item)*` and
  transcriber `$($x)*` (a different binding name, a separator, another fragment,
  a second arm or any wrapper refuses);
- no other item-position macro call and no out-of-line `mod x;` sits between
  the definition and the invocation (its unseen expansion or file could
  redefine the name);
- the invocation is at item position with no attribute, and its tokens contain
  no `$` metavariable, raw identifier, `include!`, macro definition, call to a
  file-local macro, or `cfg`/`cfg_attr` other than `cfg(test)`;
- the tokens parse cleanly as complete `fn` items (any other item refuses the
  whole invocation), at least one carrying a literal `#[test]`.

An invocation whose tokens contain `use`, `extern`, `macro_use` or
`no_implicit_prelude` (a function-local alias could rebind `assert_eq`) is still
expanded, but keeps counting as a possible macro-binding site, so an assertion
mention in it stays ambiguous instead of being credited.

The expansion is summarised alone, so it never sees the file's other items.
The proof is therefore refused, over-conservatively, when the file contains any
of the following that a wrapped test's identifiers could resolve to instead of
the glob-imported file-root item: a `fn` (other than a file-root one),
`const`, `static`, `struct`, `enum`, `union`, type alias, trait, module or
`use` binding of such a name, whether at module level or inside a pass-through
invocation's own tokens; a glob import other than `super::*`; or any other
item-position macro call, whose expansion is unseen (a sibling call to another
identity macro is exempt only when it passes the same admission as the wrapper:
no attribute, supported item context, definition in textual scope before it, no
import of its name, no unseen item macro between). A local item spelled like
the invocation's macro name (`fn suite`, `struct suite`) is refused too: the
macro and value namespaces are separate, but the name collision is treated as a
possible rebinding, which is a support restriction, not a Rust rule.

Attribute boundary: every attribute on an item emitted by any identity
invocation in the file, including a separate sibling invocation that carries no
test, must be inert (`#[test]`, `#[ignore]`, `#[should_panic]`, `#[allow(..)]`,
or an attribute the shared source-preserving authority admits). Any other
attribute may rewrite the item into a different binding, so the file is
refused. `#[should_panic]` and `#[ignore]` tests stay indexed but earn no
oracle credit.

Name comparison strips a raw-identifier prefix (`r#gate` binds `gate`). A
`#[test]` function is exempt from binding collection only while no emitted
token mentions its name beyond its own declaration; a `#[test] fn gate` beside a
call to `gate` is a rebinding and the file is refused. Bindings scoped inside a
function body are left to the expansion's own summary. The boundary is
name-based and file-wide, not a resolver: it does not model visibility or
`#[path]` or out-of-line modules beyond refusing across them, and it refuses
legitimate nested-owner layouts. The expansion is the invocation's own text,
indexed with the same pinning and assertion admission as a generated test; the
refusal above is the only shadow authority for these tests, because the
generated-test path does not provide one (#9967). Macros defined in
another file, imported or `#[macro_use]` macros (`tokio`-style `cfg_*!`
wrappers, `proptest!`, `rstest` macros) stay unindexed.

## Macro Definition Edits

A changed line that lies wholly inside a `macro_rules!` definition (matcher or
transcriber text, including `#`, `use` and `mod` lines that the transcriber
emits) is macro token text, not a Rust expression. The probe seeder emits one
`static_unknown` probe per definition and diff side (keyed by name and start
line) and no expression-family probe, so a matcher arm such as
`($args:ident) => {` is never graded `weakly_exposed`. A line that also holds
code outside the definition's byte extent keeps normal seeding, and lines in an
inline test module stay test evidence. Only `macro_rules!` is covered (including
raw-identifier names); macros 2.0 are not. An unclosed definition runs to the
end of the file, which is an approximation for an edit in progress.

## Audited proptest singleton profile (#10839, partial #6643)

The #5051 quarantine remains the default. One separate positive producer may
admit a function-form property only when all of the following are established:

1. The importing package's actual resolved Cargo edge selects crates.io
   `proptest 1.11.0`, with lock checksum
   `4b45fcc2344c680f5025fe57779faef368840d0bd1f42f216291f0dc4ace4744`.
   The existing registry/configuration receipt owner supplies this proof.
   Renaming, path/git/substituted providers, optional/conditional edges,
   nondefault dependency declarations and unaudited feature unions refuse.
   Cargo executable and ordinary registry-cache integrity remain instrument
   assumptions; a manifest or lockfile spelling alone supplies no authority.
2. The file is a current Cargo `lib` or integration `test` target root with
   ordinary test collection. Harness/test disabling, required-feature targets,
   custom target layouts that cannot be established, and proc-macro libraries
   refuse. The macro is an item at the source file's root, outside inline
   modules. Generated functions have no original AST function; line-based
   scope fallback cannot establish a same-line module's value namespace.
   The property carries exactly one `#[test]`; inert documentation and lint
   attributes are allowed, and source-role provenance also holds.
3. Calls use canonical `proptest::proptest!`, `proptest::strategy::Just` and
   `proptest::prop_assert`/`proptest::prop_assert_eq` paths (optionally leading
   `::`). The initial closed
   source binding context excludes imports, macro definitions, out-of-line
   modules, root/attribute rebinding and unknown item attributes/expansions.
   Raw-spelled declarations and bindings also refuse, including property
   names and parameters: the current scope producer retains `r#name` literally,
   so it cannot prove its equivalence to the ordinary `name` spelling.
   Each property has one simple bool or explicitly suffixed primitive integer
   literal `Just` parameter (a negative literal requires a signed suffix), a
   one-line declaration header and one-line assertion invocations. At most 32
   properties per 64 KiB macro and 16 statements per body are read.
   Unsuffixed integers refuse: copying a single inferred parameter into
   multiple call/comparison contexts could select different numeric types.
4. The source uses the audited default runner configuration. Every ambient
   `PROPTEST_*` override and every applicable Cargo `[env]` property override
   refuses, including nonzero overrides: function macros call
   `contextualize_config` after cloning the source configuration. A literal
   `with_cases` alone would not prove a nonzero run. Config/lock/environment
   identity participates in classified-cache lookup, including every resolved
   in-root lib/test target's source-directory configuration consulted at
   admission. Nested `tests/.cargo` and member-local configuration cannot
   retain a stale favorable classified result. Property admission is recomputed
   from raw cached facts when an index is reconstructed or reused.
5. The body is straight-line direct `prop_assert!` on a bool owner call (or its
   negation), or `prop_assert_eq!` with one owner-call operand
   and one independent integer/bool literal or the known `Just` value. Call
   arguments are those same literals. Exact arity is required; diagnostics can
   execute on failure and return `Ok(())`, so they are not discarded silently.
   A parameter shadowing the callee, a self-comparison, model expression,
   helper result, closure, loop, early return, filter or other strategy refuses.
   `prop_assert_ne!` remains unsupported: it evaluates `!=`, whereas
   `std::assert_ne!` negates `==`; custom `PartialEq::ne` can distinguish them.

The provider's function macro wraps the body in a result-returning callback
and turns runner failure into test failure. That audited path permits a short
ordinary-assertion interpretation, with original source lines retained. It
does **not** make `prop_assert*` non-returning macros outside this callback.
A generation-owned receipt binds the exact generated TestFact and its local
interpretation; raw cached or deserialized facts cannot manufacture it. The
registration key remains distinct from that exact authority: if later oracle
policy changes the generated fact, diff and repository relation discovery
withhold it instead of treating a missing exact receipt as an ordinary test.
The original matching receipt is still required for both source and namespace
interpretation.
The receipt also retains the normalized function-body scope and the original
file-root bindings. Qualified owner-call input rows use the existing resolver
with those scopes: a generated function has no original AST function, while a
standalone synthetic file would incorrectly erase root module/type shadows.
Raw-spelled module/type shadows receive no generated test or activation input
row; a later non-exposed verdict alone would not establish that boundary.
The existing owner identity, operand, equality-dispatch, activation, propagation
and discriminator rules still decide the result. In particular, registration
of a nonzero/inequality check does not make it an exact discriminator.
Diff and repository evidence additionally bind every owner-name call in an
admitted property through the existing free-owner authority before any evidence stage.
The covered positive uses a canonical library-qualified owner call. Bare,
`self`/`super`, method/associated, generic, re-exported or otherwise unresolved
forms stay withheld wherever that authority cannot establish them; registration
and `Just` spelling alone do not grant owner credit. A mixed property cannot
lend a different function's boundary input to a legitimate owner call.

Admission is per property after every sibling's declaration boundary and name
is understood. A refused body or strategy does not erase an independently
admitted sibling. Every generated sibling name, including an unsupported one,
remains in the admitted property's root namespace. A partial macro retains
the existing `rust_macro_reach_unresolved` limitation for its unsupported
siblings; the limitation is removed only when every property is admitted.
Unbounded declarations, duplicate names or an unreadable macro structure
refuse the entire invocation. A supported ordinary assertion beside it remains
available. CLI, JSON and MCP consume the same facts and evidence; no new repair
route or support-tier promotion follows from this registration.

The retained integration fixture and
`crates/ripr/tests/registered_proptest_profile.rs` enforce provider/target/
environment currentness, cold/warm behavior, independent ordinary evidence,
classified-cache hit/edit/cold-parity/revert behavior, same-line module shadow
and custom inequality refusals, and native original/wrong-owner, zero-cases,
diagnostic-return and weak-check controls. Native runtime truth stays separate
from static exposure.

### Repository provider-failure evidence (#10864)

A supported property invocation whose existing offline provider verification
failed carries that source-bound failure into both full and compact repository
seam evidence. The shared property-mention selector uses the same retained
package authority and failure preference as the finding pipeline. It creates
no new resolver or provider admission.

When no independent owner path is established, the repository reach is opaque
with `rust_macro_reach_unresolved`; activation, propagation, observation and
discrimination remain unknown. No related test, observed value, missing
boundary discriminator or proposed new test target may be borrowed from the
unverified invocation or nearby tests. An established ordinary owner path keeps
its existing evidence independently of the failed property registration.

The full evidence record retains the sanitized operational diagnosis and exact
recovery guidance produced by the existing provider-diagnostic owner. Its
canonical item is a static limitation, rather than advice to add a missing
test. The compact summary carries matching class/limitation aggregates; it does
not expose per-seam diagnosis text. A metadata capture failure recommends
repairing temporary-directory access, while an unsuccessful metadata exit keeps
the same-root offline/locked inspection command. Neither guesses a package
name from exit 101 or starts an online retry.

Classified cache identity distinguishes these existing typed failure outcomes;
unchanged source alone cannot retain the previous failure's recovery advice.
A complete admitted provider identity continues using its existing validation
digest. Both full and compact semantic cache generations change together.

The classified key and evidence use the same completed verification of each
eligible provider (Anyhow, serde_json, proptest and Bolero) in one analysis
pass. A new pass verifies again before a warm lookup. The registry verifier's
independent Cargo reads and input consistency checks still apply (#16445).

Source-backed controls:

- `registered_proptest_profile/provider_diagnostics.rs::classified_key_and_evidence_share_the_first_provider_outcome`
  compares a one-shot failure with recovery and both warm results on unchanged input.
- `facts/proptest/metadata_failure_tests.rs::repository_provider_failure_uses_the_same_source_bound_diagnosis`
  covers both evidence paths, no borrowed evidence, full-record actionability,
  changed-source refusal and the independent ordinary owner path.
- `crates/ripr/src/analysis/seam_cache/tests.rs::property_cache_identity_separates_operational_failure_recovery`
  distinguishes unsuccessful metadata, capture failure, refused eligibility and
  verified identity.

Installed healthy/withheld/repeat/restored qualification remains an execution
requirement on the identified wheel and unchanged fixture/Cargo home/RIPR cache.
Source tests and cache-key checks do not establish that installed journey.

### Original empty-string property (#10843)

An additional closed profile reads the unchanged `empty_string` function in
Perl-LSP's `prop_utf16_roundtrip.rs` at
`6ffb36a1d2eff471407badf15721452696850d68`. It uses the same provider, target,
configuration, cache and exact-receipt authority above. The entire original
file is retained in `crates/ripr/tests/fixtures/proptest_empty_string`, with
its source hash and standalone-fixture adaptations documented there.

The profile admits one file-root proptest invocation and exactly one
`Just(String::new())` input. In addition to canonical paths, the single exact
`use proptest::prelude::*;` import supplies the audited `proptest`, `Just` and
`prop_assert_eq` exports. Foreign globs, aliases, imports or declarations
shadowing those names or `String`, unknown attributes, macro definitions and
out-of-line test modules refuse. This is a receipt-local interpretation; the
general foreign-glob and trusted-macro policies do not change.

Opaque sibling strategies and bodies still expand, so they cannot be assumed
binding-free. The profile refuses their attributes, namespace declarations,
macro definitions and unknown nested macro invocations. Elsewhere in the file
the only accepted expression macros are unshadowed audited proptest assertions
and `prop_oneof`, plus the standard `vec` and `assert_eq` forms used by the
original source; their argument token trees receive the same nested check.
This prevents an unsupported sibling or helper from exporting a crate-root
macro that replaces a bare prelude assertion. These allowances establish only
absence of crate-root binding emission, not property evidence for the
unsupported sibling.
The provider's transitive call-site `vec`, `concat` and `file` macro bindings
must also remain unshadowed, even when no such call appears literally in the
source. Raw import spellings are refused rather than treated as distinct names.
The same existing resolved Cargo receipt must also show that the consumer does
not supply `std`, `core` or `alloc` through a dependency name, dependency rename,
resolved dependency-library name or its own target name. Provider expansions
use those standard roots at the call site, so canonical proptest identity alone
cannot establish them. This extra refusal applies only to the empty-String
profile; it adds no metadata process or independent cache authority.

The four body statements must bind a two-element tuple from an explicitly
imported free-function call with `(&s, 0)`, compare the same ordered tuple to
`(0, 0)`, bind a second free-function result from `(&s, first, second)`, and
compare that same result to `0`. Both imports must be unrenamed and their
owners must resolve through the existing free-owner authority. This profile
also accepts a library-root `pub use child::owner` through exactly one
unrenamed composed child module; absolute extern paths, renamed children,
competing bindings and ambiguous composition refuse. Ordinary tests gain no
new import-resolution authority from this profile. Discarded or overwritten results,
reordered tuple fields, diagnostics, extra statements, assignments and other
control flow refuse.

The interpreted body retains the standard `String` construction, shared
borrow, original owner calls, tuple destructuring and result bindings. Only
the provider-bound assertion spelling changes. A private receipt carries the
empty input value to ordinary repository and diff value resolution: substituting `""` into the
source would change `&String` to `&str` and could change generic behavior.
Tuple components are **not** substituted with asserted literals. The ordinary
owner, activation, propagation and discriminator rules still decide which
seams receive evidence; registration is not a proof that every branch or
return is reached. Source/assertion lines are preserved.

The other Unicode strategies, model helpers and loop properties in the same
original file remain unsupported and retain their limitation. General string
domains, arbitrary tuple/result flows, ranges, relational/model reasoning,
the non-macro bool-helper corpus row, QuickCheck, `TestRunner::run/run_one`,
repair and installed daily-use acceptance remain open under #6643 and its
supporting issues. The original-workspace native witness and this static
source-profile acceptance remain separate evidence planes.

### Returned QuickCheck property is not an absent assertion (#6643)

A `#[quickcheck]` or `#[quickcheck_macros::quickcheck]` function whose
written return type is `bool` or `TestResult` fails through the value it
returns; the harness checks it. With no assertion macro in its body, its
related-test row used to read `has no assertion`, and the finding told the
reader to add an assertion the property already has. Such a row now reads
`assertion_admission_unproven`. The finding gains an evidence line that starts
with "QuickCheck property returns its check:", names the property, and says
ripr does not read its returned check. When every
oracle-crediting related test is such a property (or a #9981 forwarded
callback limit), the observe and discriminate summaries use the refused-context
wording (`rust_assertion_context_unestablished`) instead of the no-assertion
wording, which also replaces the add-an-assertion next step.

This grants no oracle, strength or class: the returned expression stays
unread, so the class is decided exactly as before. A property with no return
value, a plain `#[test]`, and an attribute that merely ends in `quickcheck`
(`#[my::quickcheck]`) keep their previous reading. A same-named local
`quickcheck` attribute is not distinguished; that can only withdraw an absence
claim, never add credit. Reading the returned relation as evidence remains the
open model/relational acceptance of #6643.

## Wire Format

| Field | Value when fires | Value when not fires |
|---|---|---|
| `classification` | unchanged (`no_static_path`, or `weakly_exposed` on the proximity-only or mixed weak-direct path) | unchanged |
| `static_limit_kind` | `rust_macro_reach_unresolved` | omitted / unchanged |
| `stop_reasons` | includes `macro_reach_unresolved` | unchanged |
| `related_tests` | unchanged (witness is not added) | unchanged |
| `evidence` | limitation prose plus concrete macro witness pointer | unchanged |

## Non-Goals

- Full macro expansion.
- Promoting to `weakly_exposed`, `reachable_unrevealed`, or `exposed`.
- Emitting a repair packet.
- Inferring macro hygiene, generated items, trait dispatch, or visibility.
- Solving all macro-heavy Rust reachability cases.

## Acceptance Examples

1. [abstain] **Macro-boundary limitation fires**: an integration test calls `outer()`;
   `outer()` invokes `call_inner!`; same-repo `macro_rules! call_inner` mentions
   changed owner `inner`. Result: `no_static_path` plus
   `static_limit_kind: rust_macro_reach_unresolved`.
2. **No owner mention**: `outer()` invokes `call_other!`, but the macro
   definition does not mention changed owner `inner`. Result: unchanged bare
   `no_static_path`.
3. **External macro**: `outer()` invokes a macro whose definition is not in the
   indexed repo source. Result: unchanged bare `no_static_path`.
4. [abstain] **Lexical transitive path exists**: the RIPR-SPEC-0114 witness fires first.
   Result remains a transitive/public-API limitation, not macro-reach. For
   integration-test witnesses, RIPR-SPEC-0118 refines the kind to
   `rust_integration_public_api_path_unresolved`; non-integration witnesses
   keep `rust_transitive_reach_unresolved`.
5. [abstain] **Proximity-only finding** (#7071): the only related test shares the
   owner's file and calls `outer()`, which invokes `call_inner!`. Result:
   `weakly_exposed` plus `static_limit_kind: rust_macro_reach_unresolved` and a
   next step naming the witnessing test.
6. [abstain] **A recognized weak direct oracle also calls the owner** (#7542): same macro shape plus
   `assert!(inner(2) > 0)`, while the opaque `outer_triples` route asserts
   `outer(4) == 12`. Reach stays `yes` and classification stays `weakly_exposed`,
   but the finding names `rust_macro_reach_unresolved` and `outer_triples`.
   It does not advise writing an assertion before that route is inspected.
   A direct confirmed discriminator is example 13.
   A direct call with no recognized oracle is outside this mixed gate. An
   unread assertion macro with the owner in its arguments remains governed by
   RIPR-SPEC-0120 (#7089), including when dependent reach exceeds its budget.
7. [abstain] **Owner handed to a local macro as an argument** (#6614): `doubled()`
   holds `twice!(inner)` and never calls `inner`; the only same-repo
   `macro_rules! twice` is unique and every source mentioning `macro_rules`
   parses. The chain records a macro-argument hop that forwards no result,
   binds no activation and pairs no boundary. A related test calling
   `doubled()` that holds an exact oracle in any operand shape
   (`assert_eq!(doubled(), 14)`, `let d = doubled(); assert_eq!(d, 14)`)
   reads `propagation_unknown` (`helper_result_not_forwarded`), neither
   credit nor gap. Weak-only tests and shapes that form no edge are
   example 14.
8. **Same-file test table** (#6925): a file defines `macro_rules! edge_table`
   with `$($name:ident($width:expr, $limit:expr, $want:expr))*` whose
   transcriber emits one `#[test] fn $name` asserting `fits_edge($width,
   $limit)` per row, and invokes it with rows under, on and over the limit.
   The owner is reached through the generated tests and the boundary row
   discriminates it, so it reads `exposed`, exactly as the same three tests
   written by hand. Rows that never touch the boundary read `weakly_exposed`;
   rows that discard the result read `reachable_unrevealed`; rows written
   `name => (..)` with a matcher that spells the `=>` expand like the other
   layouts, so the same boundary row discriminates; an arrow the matcher does
   not spell, a spaced `= >`, or a longer punct ending in `=>` registers no
   test and keeps `no_static_path`.
9. **Table generated by a macro defined in another file** (#6925):
   `tests/support/mod.rs` defines the `imported_table!` table macro and
   `tests/modules.rs` declares `#[macro_use] mod support;` and invokes it with
   rows under, on and over the limit (or a child module `mod rows;` declared
   after the import invokes it). The rows are the same generated tests as in
   example 8, so the owner reads `exposed` and rows that never touch the
   boundary read `weakly_exposed`. The same table invoked from a module
   declared with `#[path = ".."]` indexes nothing and keeps `no_static_path`.
10. **Table generated by an exported macro named by path** (#10298):
   `tests/export_support/mod.rs` defines `exported_table!` with
   `#[macro_export]`, and `tests/export_rows/mod.rs` names it with `use
   crate::exported_table;` and invokes it with rows under, on and over the
   limit. The owner reads `exposed`, as in example 9. When another module of
   the same crate defines a macro of that name, the table indexes nothing
   and keeps `no_static_path`.
11. **Table generated by an exported macro called by crate path** (#10298):
   `tests/export_call/mod.rs` invokes `crate::crate_called_table! { .. }`,
   exported from `tests/export_support/mod.rs`, with no `use`. The owner reads
   `exposed`, as in example 10. Adding a bare `crate_called_table!` call to
   the same file indexes nothing.
12. **Table generated by an exported macro named in a use group** (#10298):
   `tests/export_group/mod.rs` spells `use crate::{NOTE, grouped_table};` and
   invokes `grouped_table! { .. }`. The owner reads `exposed`, as in example 10,
   and the unrelated `NOTE` import stays valid. A renamed, nested or glob group
   member is not followed.
13. **A direct confirmed discriminator beside the macro shape** (#7542, split
    from example 6): the same macro shape, with a direct call to the owner
    that a recognized exact oracle confirms, gets no new limit, including when
    another weak stage leaves its overall class `weakly_exposed`.
14. **Weak-only or edgeless macro-argument shapes** (#6614, #7549, split from
    example 7): a test calling `doubled()` whose oracles are all weak on their
    own terms (`assert!(doubled() > 0)`, under the RIPR-SPEC-0159 weak-oracle
    rule) keeps the prior evidence, and no edge forms for an owner named only
    in a string literal, a caller that binds a local or parameter of the
    owner's name, or a second invocation site.
15. **Flat bin module identity** (#19001): with `[[bin]] path =
    "src/bin/cli.rs"` and `autobins = false`, `mod pricing; mod other;` in
    `cli.rs` mount `src/bin/pricing.rs` and `src/bin/other.rs` as modules
    `pricing` and `other` of the `cli` crate. A test in `cli.rs` calling
    `crate::other::owner(100)` is not a direct owner call of the changed
    `pricing::owner` and binds no input to it, as in the library crate; the
    same test calling `crate::pricing::owner(100)` keeps `direct_owner_call`.
    A file Cargo also roots as a bin target (`autobins` on, or a `[[bin]]`
    named for it with an inferred path), named by another target, the
    library or the build script, declared by several roots or remapped with
    `#[path]` keeps the prior reading, as does any file whose root is not an
    explicit `[[bin]] path` beside it. A nested module of a
    mounted file (`src/bin/pricing/sub.rs`) keeps its prior placement, which
    can only refuse credit.

In examples 9 to 12 the bare owner call inside the generated test resolves
through the owner's call identity at the invoking file. A `#[path = ".."]` in
another integration-test file of the package (`tests/modules.rs` mounting
`other/rows.rs`) does not switch that identity off when every such literal
stays below its own directory: it only rearranges that test crate, so the
owner's module path is unchanged (#12771). A `..` segment, an absolute, drive
or backslash literal, a raw string, a `cfg_attr` carrier, a `#[path]` inside a
macro body, a file that does not parse, any `#[path]` outside `tests/`, or an
owner that itself lives under `tests/` keeps it off, and the owner reads
unresolved rather than credited.
A `path = ".."` argument of another attribute (`#[utoipa::path(get, path =
"/pets")]`, `#[template(path = "x.html")]`) is no `#[path]`, whether or not a
`cfg_attr` introduces that attribute, and moves no module (#23145).

## Required Evidence

- `StaticLimitKind::RustMacroReachUnresolved` in
  `crates/ripr-contract/src/domain/language.rs`.
- `StopReason::MacroReachUnresolved` in `crates/ripr-contract/src/domain/probe.rs`.
- Macro-boundary witness logic in
  `crates/ripr/src/analysis/classify/transitive_reach.rs`.
- Rust adapter wiring in `crates/ripr/src/analysis/language/rust/mod.rs` for diff
  and repo modes.
- Pure fixture: `fixtures/rust_macro_reach_limitation/`.
- Mixed direct/macro fixture: `fixtures/rust_mixed_direct_macro_reach/`.
- Honesty corpus member in
  `fixtures/evidence-promotion-honesty-corpus/corpus.json` asserting
  `must_emit_limitation`, `expected_limit_kind: rust_macro_reach_unresolved`,
  `must_disclose_limitation_detail`, and `must_remain_non_promoted`.

## Test Mapping

- `crates/ripr/tests/flat_bin_module_identity.rs::flat_bin_sibling_module_call_is_not_a_direct_owner_call`
- `crates/ripr/src/analysis/probes/diff/source_currentness_tests.rs::macro_rules_definition_lines_seed_one_static_unknown_not_expression_probes`
- `crates/ripr/src/analysis/probes/diff/source_currentness_tests.rs::removed_macro_rules_lines_do_not_seed_expression_probes`
- `crates/ripr/src/analysis/probes/diff/source_currentness_tests.rs::same_named_macro_definitions_each_seed_their_own_unknown`
- `crates/ripr/src/analysis/probes/diff/source_currentness_tests.rs::macro_inside_an_inline_test_module_seeds_no_probe`
- `crates/ripr/src/analysis/probes/diff/source_currentness_tests.rs::attribute_only_edit_inside_a_macro_seeds_unknown_on_both_sides`
- `crates/ripr/src/analysis/probes/diff/source_currentness_tests.rs::a_line_mixing_a_macro_definition_and_other_code_keeps_normal_seeding`
- `crates/ripr/src/analysis/probes/macro_definition/tests.rs::extents_cover_matcher_and_transcriber_lines`
- `crates/ripr/src/analysis/probes/macro_definition/tests.rs::prose_and_lookalikes_are_not_definitions`
- `crates/ripr/src/analysis/probes/macro_definition/tests.rs::an_unclosed_definition_runs_to_the_end_of_the_file`
- `crates/ripr/src/analysis/probes/macro_definition/tests.rs::an_unclosed_definition_with_trailing_non_ascii_does_not_panic`
- `crates/ripr/src/analysis/probes/macro_definition/tests.rs::paren_and_bracket_delimiters_are_definitions`
- `crates/ripr/src/analysis/probes/macro_definition/tests.rs::nested_braces_and_repetitions_close_at_the_outer_delimiter`
- `crates/ripr/src/analysis/probes/macro_definition/tests.rs::a_brace_char_literal_does_not_unbalance_the_extent`
- `crates/ripr/src/analysis/probes/macro_definition/tests.rs::spacing_around_the_bang_is_accepted`
- `crates/ripr/src/analysis/probes/macro_definition/tests.rs::two_same_named_definitions_are_both_found`
- `crates/ripr/src/analysis/probes/macro_definition/tests.rs::raw_identifier_macro_names_are_definitions`
- `crates/ripr/src/analysis/probes/macro_definition/tests.rs::a_mixed_line_is_owned_by_no_definition`
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::given_entry_path_stops_at_owner_macro_then_macro_witness_is_captured`
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::given_macro_definition_does_not_name_owner_then_macro_witness_is_none`
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::given_test_invokes_owner_macro_directly_then_macro_witness_is_captured`
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::macro_witness_pointer_uses_may_language_and_no_coverage_claim`
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::macro_reach_limitation_detail_names_edges_route_and_non_claim`
- `crates/ripr/src/output/human/tests.rs::human_output_surfaces_static_limitation_detail`
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::proximity_only_reach_through_a_macro_names_the_macro_limit`
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::a_weak_direct_test_preserves_the_unresolved_macro_witness`
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::proximity_only_reach_without_a_witness_keeps_the_gap`
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::the_owner_named_admission_needs_every_row_and_excludes_reachable_unrevealed`
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::a_weakly_exposed_owner_named_weak_assertion_keeps_its_gap_while_proximity_is_limited`
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::an_infection_unknown_private_helper_behind_a_public_entry_names_the_limit`
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::a_test_that_only_shares_the_owner_name_does_not_hide_the_test_that_reaches_it`
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::a_shared_owner_name_without_any_reaching_test_keeps_its_gap`
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::the_reading_does_not_depend_on_which_reaching_test_sorts_first`
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::proximity_only_reach_through_a_helper_names_the_transitive_limit`
- `crates/ripr/src/analysis/classify/call_identity/tests.rs::attribute_macro_on_a_generated_test_takes_no_invocation_scopes`
- `crates/ripr/src/analysis/classify/call_identity/tests.rs::std_rooted_import_keeps_invocation_scopes_unless_the_root_is_shadowed`
- `crates/ripr/src/analysis/syntax/local_test_macros/tests.rs::expands_each_invocation_with_its_arguments_and_lines`
- `crates/ripr/src/analysis/syntax/local_test_macros/tests.rs::repetition_shadowing_scope_and_order_refuse`
- `crates/ripr/src/analysis/syntax/local_test_macros/tests.rs::arm_selection_follows_count_and_fragment_shape`
- `crates/ripr/src/analysis/syntax/local_test_macros/tests.rs::a_table_invocation_expands_one_test_per_row`
- `crates/ripr/src/analysis/syntax/local_test_macros/tests.rs::separators_groups_and_plus_repetition_expand`
- `crates/ripr/src/analysis/syntax/local_test_macros/tests.rs::tables_the_expander_cannot_split_exactly_refuse`
- `crates/ripr/src/analysis/syntax/local_test_macros/tests.rs::a_local_macro_in_a_table_row_or_body_refuses`
- `crates/ripr/src/analysis/syntax/local_test_macros/tests.rs::a_table_arm_follows_simple_arms_that_do_not_fit`
- `crates/ripr/src/analysis/syntax/local_test_macros/tests.rs::a_trailing_comma_must_agree_between_matcher_and_invocation`
- `crates/ripr/src/analysis/syntax/local_test_macros/tests.rs::a_row_group_ending_in_a_comma_does_not_fit_a_group_without_one`
- `crates/ripr/src/analysis/syntax/local_test_macros/tests.rs::row_and_expansion_size_are_bounded`
- `crates/ripr/tests/macro_generated_tests.rs::a_table_generated_test_reads_like_the_hand_written_test`
- `crates/ripr/tests/macro_generated_tests.rs::a_table_the_expander_cannot_split_exactly_adds_no_test`
- `crates/ripr/src/analysis/syntax/macro_scope/tests.rs::scope_lists_top_level_definitions_and_plain_module_declarations`
- `crates/ripr/src/analysis/syntax/macro_scope/tests.rs::a_definition_with_a_multiline_token_is_not_flattened`
- `crates/ripr/src/analysis/syntax/macro_scope/tests.rs::splicing_lands_after_inner_attributes_and_adds_one_line`
- `crates/ripr/src/analysis/facts/macro_visibility/tests.rs::a_module_file_inherits_through_every_anchor_layout`
- `crates/ripr/src/analysis/facts/macro_visibility/tests.rs::a_file_with_no_generator_call_resolves_nothing`
- `crates/ripr/src/analysis/facts/macro_visibility/tests.rs::a_chain_deeper_than_the_limit_is_refused`
- `crates/ripr/tests/macro_imported_tests.rs::a_table_from_a_macro_use_module_reads_like_the_hand_written_test`
- `crates/ripr/tests/macro_imported_tests.rs::a_table_in_a_child_module_sees_the_macros_its_parent_defines_first`
- `crates/ripr/tests/macro_imported_tests.rs::a_module_the_resolver_cannot_name_exactly_adds_no_test`
- `crates/ripr/tests/macro_imported_tests.rs::an_exported_generator_called_by_crate_path_needs_no_import`
- Verdict corpus cases `macro-table-boundary-rows`, `macro-table-semicolon-rows`, `macro-table-far-rows`, `macro-table-smoke-rows` and `macro-table-arrow-rows-refused`.
- `crates/ripr/src/analysis/facts/macro_generated_tests/tests.rs::macro_generated_tests_are_indexed_at_their_invocations`
- `crates/ripr/tests/macro_generated_tests.rs::a_macro_generated_test_reads_like_the_hand_written_test`
- `crates/ripr/tests/macro_generated_tests.rs::an_uninvoked_generator_adds_no_test`
- `crates/ripr/tests/macro_generated_tests.rs::a_deferred_assertion_in_a_generated_test_is_refused_like_a_hand_written_one`
- `crates/ripr/src/analysis/syntax/passthrough_item_macros/tests.rs::literal_tests_in_an_identity_macro_are_expanded_to_their_own_text`
- `crates/ripr/src/analysis/syntax/passthrough_item_macros/tests.rs::a_macro_that_is_not_the_identity_expands_nothing`
- `crates/ripr/src/analysis/syntax/passthrough_item_macros/tests.rs::an_unseen_item_macro_between_definition_and_call_blocks_the_proof`
- `crates/ripr/src/analysis/syntax/passthrough_item_macros/tests.rs::unknown_imported_duplicate_late_and_pathed_macros_expand_nothing`
- `crates/ripr/src/analysis/syntax/passthrough_item_macros/tests.rs::rebinding_and_nested_module_variants_expand_nothing`
- `crates/ripr/src/analysis/syntax/passthrough_item_macros/tests.rs::a_local_fn_in_the_invocations_module_blocks_the_proof`
- `crates/ripr/src/analysis/syntax/passthrough_item_macros/tests.rs::binding_capable_tokens_keep_the_call_a_possible_binding_site`
- `crates/ripr/src/analysis/syntax/passthrough_item_macros/tests.rs::invocation_tokens_that_could_generate_gate_or_rename_items_expand_nothing`
- `crates/ripr/src/analysis/facts/macro_generated_tests/tests.rs::literal_tests_in_an_identity_macro_are_indexed_at_the_invocation`
- `crates/ripr/tests/macro_generated_tests.rs::literal_tests_in_an_identity_macro_read_like_the_hand_written_tests`
- `crates/ripr/tests/macro_generated_tests.rs::literal_tests_in_a_macro_that_is_not_the_identity_add_no_test`
- `crates/ripr/tests/macro_generated_tests.rs::a_function_local_weak_alias_in_a_wrapped_test_is_never_stronger_than_by_hand`
- `crates/ripr/tests/macro_generated_tests.rs::an_import_alias_after_the_identity_definition_adds_no_test`
- `crates/ripr/tests/macro_generated_tests.rs::a_binding_that_could_shadow_the_callee_never_promotes_a_wrapped_test`
- `crates/ripr/tests/helper_wrapper_reach.rs::exact_pin_through_a_local_macro_argument_abstains_as_not_forwarded`
- `crates/ripr/tests/helper_wrapper_reach.rs::any_exact_oracle_on_a_macro_argument_caller_abstains`
- `crates/ripr/tests/helper_wrapper_reach.rs::macro_argument_without_the_owner_or_an_exact_pin_keeps_the_gap`
- `crates/ripr/tests/helper_wrapper_reach.rs::owner_named_only_in_a_wrapper_string_literal_does_not_abstain`
- Verdict corpus case `old-rate-macro-arg-no-mention`.
- `fixtures/rust_macro_reach_limitation/expected/check.json`
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::mixed_macro_limit_preserves_confirmed_discrimination_and_examined_misses`
- `crates/ripr/src/analysis/language/rust/tests.rs::mixed_macro_witness_survives_dependent_scope_narrowing`
- `crates/ripr/tests/quickcheck_returned_property.rs` (returned QuickCheck
  property, #6643)
- `crates/ripr/tests/mixed_macro_reach.rs::weak_direct_oracle_preserves_the_macro_witness_in_ready_and_draft`
- `crates/ripr/tests/mixed_macro_reach.rs::strong_direct_oracle_remains_credited_beside_the_macro`
- `crates/ripr/tests/mixed_macro_reach.rs::weak_direct_without_a_test_macro_route_keeps_the_gap`
- `crates/ripr/tests/mixed_macro_reach.rs::unrelated_macro_with_weak_direct_keeps_the_gap`
- `crates/ripr/tests/mixed_macro_reach.rs::lexical_transitive_route_with_weak_direct_keeps_the_gap`
- `fixtures/rust_mixed_direct_macro_reach/expected/check.json`
- `cargo xtask check-evidence-promotion-honesty`

## Implementation Mapping

| Component | Location |
|---|---|
| Static limit enum | `crates/ripr-contract/src/domain/language.rs` |
| Stop reason enum | `crates/ripr-contract/src/domain/probe.rs` |
| Macro witness producer | `crates/ripr/src/analysis/classify/transitive_reach.rs` |
| Same-file test generator expansion | `crates/ripr/src/analysis/syntax/local_test_macros.rs` |
| Generated test indexing | `crates/ripr/src/analysis/facts/macro_generated_tests.rs` |
| Macro scope of one file | `crates/ripr/src/analysis/syntax/macro_scope.rs` |
| Cross-file macro visibility | `crates/ripr/src/analysis/facts/macro_visibility.rs` |
| Pass-through item macro expansion | `crates/ripr/src/analysis/syntax/passthrough_item_macros.rs` |
| Macro definition extents | `crates/ripr/src/analysis/probes/macro_definition.rs` |
| Generated test assertion admission | `crates/ripr/src/analysis/classify/owner_pin.rs` |
| Returned QuickCheck property miss | `crates/ripr/src/analysis/classify/refusal_miss.rs` (`is_returned_quickcheck_property`) |
| Classifier export | `crates/ripr/src/analysis/classify/mod.rs` |
| Diff/repo-mode wiring | `crates/ripr/src/analysis/language/rust/mod.rs` |
| Human witness and limitation-detail projection | `crates/ripr/src/output/human/sections.rs` |
| Output contract docs | `docs/OUTPUT_SCHEMA.md` |
| Pure fixture | `fixtures/rust_macro_reach_limitation/` |
| Mixed direct/macro fixture | `fixtures/rust_mixed_direct_macro_reach/` |
| Honesty corpus case | `fixtures/evidence-promotion-honesty-corpus/corpus.json` |

## CI Proof

- `cargo test -p ripr analysis::classify::transitive_reach`
- `cargo test -p ripr analysis::language::rust`
- `cargo xtask fixtures rust_macro_reach_limitation`
- `cargo xtask check-evidence-promotion-honesty`
- `cargo xtask check-output-contracts`
- `cargo xtask check-static-language`
- `cargo xtask check-spec-format`
- `cargo xtask check-spec-numbering`
- `cargo xtask check-traceability`
- `cargo fmt --check`

## Metrics

- Golden fixture pass: `fixtures/rust_macro_reach_limitation`.
- Mixed direct/macro golden fixture pass: `fixtures/rust_mixed_direct_macro_reach`.
- Corpus invariant: `rust_macro_reach_named_limitation` emits
  `rust_macro_reach_unresolved`, discloses a witness and limitation detail, and remains
  non-promoted at `no_static_path`.
- Existing transitive-reach fixture behavior remains unchanged.
- Corpus invariant: `rust_mixed_direct_macro_witness_not_a_gap` retains
  `weakly_exposed` and reach `yes`, names the macro limitation and witness,
  and removes unsupported repair, verify and receipt advice.
