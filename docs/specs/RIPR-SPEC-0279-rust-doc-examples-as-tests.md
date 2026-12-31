# RIPR-SPEC-0279: Rust doc examples as tests

Status: proposed

Owner: product / analysis

Created: 2026-10-15

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #6648 (code pinned only by a doc example reads as untested)

Linked PRs:

- None yet

Support-tier impact:

- No tier change. A doc example becomes one more Rust test shape on the
  existing related-test and owner-return pin paths.
- Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` and
  `.ripr/traceability.toml`.
- No schema version bump. No new oracle kind, strength, class, relation
  reason or limitation kind. A registered doc example is a `TestFact` whose
  name is rustdoc's display name (`src/lib.rs - read_u16 (line 8)`).
- Narrows RIPR-SPEC-0231's owner-return pin for this test shape only: the
  assertion gate reads the example's own source, and call identity names
  the owner only through the library's import name.

## Problem

`cargo test` compiles each runnable fenced example in a library's `///`
comments as its own crate that links the library, and runs it. Code that
only such an example pins is tested, and real mutants of it fail
`cargo test`:

```rust
/// Reads a big-endian `u16` from the first two bytes.
///
/// ```
/// assert_eq!(wire::read_u16(&[0x12, 0x34]), 0x1234);
/// ```
pub fn read_u16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}
```

ripr indexed no test for the example, so the return value of `read_u16`
read as a gap (verdict-corpus row `mined-doctest-only-read-u16`,
`false_actionable`). Crates such as `bytes` pin most of their accessors
only this way.

## Behavior

### Rule 1: which doc examples are tests

A fenced block in a `///` comment (not `////`, not `//!`, not
`#[doc = ".."]`) is registered as a test of the file that holds it when
every condition holds; anything else registers nothing.

- The file composes under its package's `src/lib.rs` library root
  through resolved `mod` edges only (no `include!`, no unresolved or
  test-only edge), and the manifest keeps that root (`autolib` on or a
  `[lib]` table present, and no `[lib] path` that names another file; a `path`
  on any other target changes nothing, #22103), leaves `[lib] doctest` on, and builds a Rust library a
  doctest can link (`lib`, `rlib`, or no `crate-type`, and not `proc-macro`).
  In a committed-history check, the analyzed commit supplies the manifest at
  the exact package directory. Its target settings and default features govern
  registration, and the selected manifests bind the example’s library import.
  Without manifest authority, nothing registers.
- The comment documents a public production function of that file: the
  first item line after it is `pub` and function qualifiers, then `fn`
  and the function's name. An item inside a `#[cfg(test)]` module, a test,
  a non-function item, a `pub(crate)` or private function (an example
  calling it from outside the crate cannot compile), or a statement in a
  function body registers nothing. Only attribute lines that close on their
  line, with at most a trailing comment, are skipped (a multi-line
  attribute refuses), so `#[inline] pub fn f` on one line
  registers nothing. Privacy of enclosing modules is not checked.
- The comment is the item's only doc fragment: no second `///` run and no
  attribute mentioning `doc` (`#[doc = ..]`, `#[cfg_attr(.., doc = ..)]`,
  and conservatively `#[doc(hidden)]`) sits between it and the item or
  directly above it. rustdoc joins every fragment into one document, so a
  fence may open in one and close in another.
- The comment holds no `<!--`, no line starting with a tag (`<details>`,
  `</div>`; autolinks such as `<https://..>` are not tags), no `~~~` line,
  no line indented by a tab and no fence indented four or more spaces. In
  those, CommonMark may read the backticks as an HTML comment, as raw HTML
  inside an HTML block, as text inside another fence, or as an indented
  code block, which rustdoc does not run as written; the scanner does not model
  Markdown blocks, so the whole comment registers nothing.
- The fence's info string is empty or every word in it, split on commas
  and spaces, is `rust` or an edition (`edition2015` to `edition2024`). `ignore`, `no_run`, `compile_fail`,
  `should_panic`, `text` and every other word refuse: rustdoc does not run
  such a block's assertions as written, or does not compile it as Rust.
- The block declares no `fn main` (rustdoc then runs the code unwrapped),
  is closed, and its code parses.

The registered test's source is synthetic: the example's code, with
hidden `# ` lines restored and `##` read as `#`, inside
`#[test] fn ripr_doctest() { .. }` whose lines are the comment's lines, so
every call and assertion fact points at the line the user wrote. Its name
follows rustdoc's display name, `<path> - <item> (line <fence line>)`, with
the bare function name as `<item>`: rustdoc qualifies a function in a
submodule (`src/codec.rs - codec::read_u16 (line 3)`), and this name does
not. It is a label, not a `cargo test --exact` filter.

### Rule 2: assertions are read from the example

The owner-return pin's assertion gate (RIPR-SPEC-0231) reads a doc
example's assertions from its synthetic source under the synthetic name,
never from the file that holds the comment, where no such function exists.
On top of the workspace's and the holding file's possible macro rebindings
(kept, conservatively), every binding site in the example itself (a
`macro_rules!`, an import, a glob, a drop-in crate) makes the names it may
bind ambiguous. A bare claims payload macro can use the example's own
`use claims::assert_ok;` or `use claims::assert_some;`, including a grouped
import. The holding package must declare an unconditional normal or dev
dependency on the registry package. A plain Cargo version requirement,
version-only table, or workspace inheritance of either can establish that
dependency. The holding package's edition determines whether Cargo accepts
legacy underscored dependency tables. A hyphenated dev table takes precedence
when both spellings appear. A malformed requirement, renamed/path dependency, shadowed
crate or macro, and an import confined to the holding file supply no such
proof. Other drop-in imports retain their binding refusal. A
`std::`/`core::`-rooted `assert_eq!` anywhere in the example refuses.

### Rule 3: the example reaches the owner through the crate name

A doc example is its own crate. Its call names the owner only as a free
call through an import name of the owner's library from the example's
package (`[lib] name`, else the package name with `-` read as `_`):

- `wire::read_u16(..)` (or a longer module path from the library root)
  reaches the owner on the RIPR-SPEC-0231 path rules, with the example's
  source in place of the test crate: a `mod`, type, trait, alias, `use`
  binding of the name, or any glob in the example refuses, as does a
  rename to the name anywhere in the workspace.
- A bare `read_u16(..)` reaches the owner only through the example's own
  `use`: exactly one binding `use wire::..::read_u16;` and no glob, or only
  globs `use wire::..::*;` that each deliver the owner. A twin item of the
  name in the example, a rename to it, or no `use` at all refuses.
- `crate::`, `self::` and `super::` name the example's crate, never the
  library: a path or `use` rooted there refuses.
- A method or associated call, and an owner with same-named rivals (whose
  identity is settled in the holding file's scopes), refuse, with one
  exception (#17427): an inherent method whose `impl` is a root item of its
  package's `src/lib.rs` relates to an example in that file as
  `direct_owner_call` when every captured call of its name is a receiver
  call (`m.doubled()`), each receiver is a value of the impl's type by the
  owner-pin receiver reader, the name has no other workspace function, and
  the example binds the type name only by `use lib::Type;` or `use lib::*;`
  through a library import name (no rename, no other `use` or glob that
  could bind it, no item of that name in the example). This is reach only:
  the example's assertion is not an owner pin under rule 2, so it cannot by
  itself make the method `exposed`.

Sharing the owner's file is not a relation for a doc example (#20306): rustdoc
runs only the example of the item it documents. An example of another function
relates to the owner only through a call, a helper or seam route, an equality
dispatch, or its own file: it stays listed when the function it documents
reaches the owner by name through functions of that file (the usual test of a
private helper), or when its code names the owner. That listing supplies no
call, input row or oracle. The owner's own example stays listed when its call
is not established. A change with no resolved owner keeps the file relation.

The same binding is required to credit a direct call in the related-test set
(#14935). A matching function name in an unresolved path supplies no reach
evidence, even when the example documents that function directly.
A top-level, unattributed `let` whose initializer is a verified claims
payload macro on the bare owner call supplies direct reach (#17673).
A separate exact comparison of the payload may then pin the return under
RIPR-SPEC-0197. Merely extracting the payload does not discriminate it.
An earlier return or diverging root statement keeps a later macro from
supplying reach. An operand that can exit the example, an invocation in
an uncalled closure, an inert token argument, and a different macro with
the same final name supply no reach through this rule.

The same resolution supplies input rows (#19478). A call that reaches the
owner under this rule, `halver::half(4)` or a bare `half(4)` bound by `use
halver::half;`, is an owner call row for the activation and boundary
readings, as the same call in an integration test is. The example's name
scopes come from its own source, and `crate::`, a bare call with no `use`,
another crate's name and a `mod` of the library's name in the example supply
no row. The library's import names come from the manifest snapshot that
admitted the example, so a committed-history run reads the committed
`[lib] name`, not the checkout's. An argument is folded only from the
example's own source: a same-named constant in the file that holds the comment
is never read, and an argument the example does not settle stays unresolved.

### Decisions

1. **The example is its own crate.** Adopted: scopes, macro bindings and
   call identity come from the synthetic source. Rejected: reading the
   holding file, where `crate::read_u16` would resolve to the owner and
   the module's `use` items would be in scope; neither is true in the
   compiled example.
2. **Fail closed on fences.** Adopted: an allow-list of fence words.
   Rejected: a deny-list of known modes, which would admit a block in an
   unknown language or mode as a running test.
3. **Free calls only.** Adopted: method, associated and rival-owner calls
   refuse. Typing a receiver or telling rivals apart reads file scopes
   that are not the example's. #17427 relaxes this for reach only: an
   inherent method's receiver call relates the example when the example's
   own `use` binds the type to the library root and the receiver reader
   types the receiver. Rejected: crediting the example's assertion as an
   owner pin, which would still read the receiver's identity from scopes the
   example does not have.

## Required Evidence

- Unit tests pin the fence allow-list, hidden-line restoration, the `fn
  main` refusal, the target and manifest refusals, the test-module refusal
  with its control, and that a synthetic source answers only for its
  registered test.
- Public-API tests pin rule 3's admitted forms and each refusal against a
  control that pins.
- On the Rust verdict corpus, `mined-doctest-ignored-read-u16-le` does not
  move and no row becomes `false_exposed`. `strsim-sorensen-dice-equal`
  moves from `false_actionable` to `ideal`: `sorensen_dice`'s doc example
  (`use strsim::sorensen_dice;`, `assert_eq!(0.0, sorensen_dice("", "a"))`)
  is the discriminator the runtime truth records. `mined-doctest-only-read-u16`
  reaches the pin, and its `header_case!` wrapper no longer makes
  `assert_eq!` ambiguous (#8113), so it moves from `false_actionable` to
  `ideal`: its one scored finding reads `exposed`. The `call_deletion`
  finding on the deleted return tail that once kept it a gap no longer
  appears on current main.

## Non-Goals

- `//!` crate-level examples, `#[doc = ".."]` attributes, examples on
  structs, traits, modules and other non-function items, and examples in
  binaries or moved library roots.
- Examples with `fn main`, and fences rustdoc runs with a changed outcome
  (`should_panic`) or not at all (`no_run`, `ignore`).
- Method, associated and trait calls from an example as owner pins; owner
  identity among same-named rivals. An inherent method's receiver call
  relates the example for reach only (rule 3, #17427).
- A runtime claim: a registered example is static evidence that a test
  appears to discriminate, not a claim that it compiles or passes.
- Resolving a cfg gate beyond the default-feature rule below: any
  `#[cfg(..)]` or `#[cfg_attr(..)]` between the comment and the item other
  than `#[cfg(doctest)]` and a gate that is provably true under the package's
  default features, and any inner `#![cfg(..)]` (or
  `#![cfg_attr(.., cfg(..))]`) on the file that is not, refuses the example
  instead of guessing whether default `cargo test` enables the gate (#8639).
  Target, custom `--cfg` and non-default feature values are not evaluated.

### Default-feature cfg gates (#12230)

A `cfg` gate on the documented item, or an inner `#![cfg(..)]` on its file,
does not refuse the example when the predicate is provably true in a plain
`cargo test` of the package, that is, with exactly the package's default
features. The answer is three-valued and only "provably true" admits:

- `feature = "name"` is true when `name` is in the closure of the package
  manifest's `[features] default = [..]`. Closure follows plain feature
  names through `[features]`; a declared `default` feature is itself
  enabled, and a `dep:name` or weak `name?/feature` entry adds no feature
  name. A name with no `[features]` entry counts only as an optional
  dependency's implicit feature: an `optional = true` entry of the package's
  `[dependencies]` or `[build-dependencies]` (target tables included) that
  no `[features]` list spells as `dep:name`. That implicit feature is enabled
  either by a default entry naming it or by a plain `name/feature` entry in
  the closure, which enables the dependency. Anything else names nothing
  Cargo would enable.
- `all(..)` is true when it has at least one operand and every operand is
  true. `any(..)` is true when at least one operand is true.
- `doctest` is true; it is the one non-feature name rustdoc sets.
- `not(..)` is never true: a feature absent from the default set can be
  switched on by a sibling workspace member or `--features`, and a feature
  in the set can be switched off by `--no-default-features`, so no negation
  is resolved. Every other name, key-value, target predicate, custom `--cfg`
  value and any text this resolver cannot parse is not true.
- A feature absent from the default closure is not true, even when the
  manifest declares it.
- Without a readable manifest `[features]` table (missing manifest authority,
  a `default` or feature entry that is not an array of strings), no feature
  is true.
- `#[cfg_attr(..)]` between the comment and the item still refuses. An
  inner `#![cfg_attr(.., cfg(..))]` still gates the file.

This assumes the plain command rustdoc is run with. A repository whose CI runs
doctests with `--no-default-features` or a custom feature set is outside it,
exactly as an ungated example is read as running under the default command.

### Enclosing cfg gates (#12453)

rustdoc compiles a doc example only when the documented item is compiled, so
a gate on anything that encloses the item gates the example, not just a gate
on the item itself. The same rule that reads the item's own gates applies to
every enclosing gate, and only "provably true" admits:

- Inside the file: a `#[cfg(..)]` or `#[cfg_attr(..)]` on a `mod`, `impl`,
  `trait` or `extern` block that holds the documented function. An inline
  module nested in another is read at every level.
- Across files: the `mod name;` declaration, in the declaring file, of every
  file on the path from the library root to the documented file, including a
  `#[path = ".."]` form, and every inline module that holds that declaration.
  An inner `#![cfg(..)]` on a declaring file gates it as well.
- `#[cfg(doctest)]` and a gate provably true under the default features
  (above) admit, on an enclosing item as on the documented one.
  `#[cfg_attr(..)]` on an enclosing item refuses, as it does on the
  documented one.
- Fail closed: a declaring file that is not in the analyzed set, or a
  declaration this reader cannot find at the recorded line, refuses the
  example. An enclosing item whose attribute text cannot be parsed refuses.

Negative controls: a `#[cfg(feature = "extra")]` (feature absent from
`default`) on an enclosing `mod`, on an enclosing `impl`, and on the
`mod wire_mod;` declaration of the file that holds the example, including
`any(extra, other)` and the `#[path]` form, each register nothing. The same
gates with `feature = "alloc"` in the default closure, and `cfg(doctest)`,
still register.

## Acceptance Examples

1. The `read_u16` example above, with the diff rewriting its body: the
   return value reads `exposed`.
2. As example 1 with `use wire::read_u16;` (or `# use wire::read_u16;`, or
   `use wire::*;`) and a bare `read_u16(..)`: `exposed`.
3. As example 1 under ```` ```ignore ````, ```` ```no_run ````,
   ```` ```should_panic ````, ```` ```compile_fail ```` or
   ```` ```text ````: no test is registered; the return value is not
   `exposed`.
4. As example 1 with `crate::read_u16(..)`, `self::read_u16(..)`,
   `use crate::read_u16;` or a bare call with no `use`: not `exposed`.
5. As example 1 with a local `mod wire { .. }`, a local
   `fn read_u16`, `use std::convert::identity as read_u16;`, a local
   `macro_rules! assert_eq`, or `std::assert_eq!`: not `exposed`.
6. A method `Reader::read_u16` documented with
   `reader.read_u16(..)`: not `exposed`, while the same comparison in a
   unit test is. With `use wire::Reader; let reader = Reader;` the example
   relates as `direct_owner_call` and reach reads `yes`, still not
   `exposed`; with `let reader = wire::Reader;`, a rename, a missing import
   or the example's own `Reader`, it does not relate (#17427).

## Test Mapping

- `crates/ripr/src/analysis/facts/doctests/tests.rs`: rule 1 and the enclosing cfg gates (#12453).
- `crates/ripr/tests/doctest_owner_pins.rs`: rules 2 and 3, examples 1 to 6.
- `crates/ripr/tests/doctest_owner_rows.rs`: rule 3 input rows (#19478).
- `crates/ripr/src/analysis/classify/related_tests/doctest_method/tests.rs`
  and `fixtures/rust_method_own_doctest`,
  `fixtures/rust_method_doctest_local_type`: the inherent-method reach
  exception of rule 3 (#17427).
- `fixtures/rust-verdict-corpus`: `mined-doctest-only-read-u16`,
  `mined-doctest-ignored-read-u16-le`, `spec0279-doc-use-bare-call` and
  `strsim-sorensen-dice-equal`.

## Implementation Mapping

- `crates/ripr/src/analysis/facts/doctests.rs`: `register_doctests`,
  `doc_examples`, `DocExample::synthetic_source`.
- `crates/ripr/src/analysis/facts/member_crates.rs`:
  `MemberCrates::runs_library_doctests`, `MemberCrates::default_library_features`.
- `crates/ripr/src/analysis/facts/doctests.rs`: `gate_is_provably_true`.
- `crates/ripr/src/analysis/facts/doctests/enclosing.rs`: `enclosing_gate_refuses`.
- `crates/ripr/src/analysis/facts/index.rs`: `RustIndex::doctest_source`.
- `crates/ripr/src/analysis/classify/related_tests/doctest_method.rs`:
  `doctest_calls_inherent_owner` (#17427).
- `crates/ripr/src/analysis/classify/owner_pin.rs`:
  `OwnerPinSyntax::doctest_refusal`, `OwnerReturnPin::admits`,
  `FreeOwnerBinding::path_reaches_owner_uncached`,
  `FreeOwnerBinding::doctest_bare_call_reaches_owner`,
  `test_crate_binds_root`, `source_may_bind_root`.

## Metrics

- `rust_doc_example_mismatch`: acceptance examples whose observed reading
  differs from this spec. Target: zero.
