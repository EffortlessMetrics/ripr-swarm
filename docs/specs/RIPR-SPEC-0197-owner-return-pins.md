# RIPR-SPEC-0197: Owner-return pins through calls that name the owner

Status: proposed

Owner:

Created: 2026-09-29

Linked proposal:

Linked ADRs:

Linked plan:

Linked issues:

- #4478 (confirm a return value pinned by `assert_eq!` on the owner's own call)
- #9478 (bounded typed function-pointer calls and owner path values in
  `.map`; macro and executor credit remain separate work)
- #5027 (share bounded equality execution admission with ErrorPath and Predicate)
- #5040 (typed async-harness execution provenance; explicit unsupported boundary)
- #3727 (parser-backed call identity; this spec adds the owner's item
  container fact, not parser-derived `CallFact`)
- #6675 (a binary bitwise `|` tail is unconditional; closures and `||` stay refused)
- #7969 (a pure `&&`/`||` chain pins on a call that evaluates every operand)
- #6692 (a hand-written `Clone` field pinned by `assert_eq!(recv.clone(), recv)` through derived equality)
- #19467 (step 1: an inert nested `fn` in the test body does not refuse the
  binding gate)
- #20115 (the always-failing reading through a `pretty_assertions` import)
- #6957 (the owner's own enclosing module is not a shadow: nested
  production declarations keep their pin)
- #6950 (an out-of-line parent module declaring the receiver shadows it:
  the parent chain refuses the pin and direct reach)
- #7067 (a single-file `use ... as <name>` rename rebinds the receiver in
  either spelling: the raw form refuses the pin and direct reach too)
- RIPR-SPEC-0219 verdict corpus: `assert!(owner(..))` on a bool owner read
  as a weak relational check (bool-owner pins below)
- #6482 (an `assert_eq!` in a test-local check helper the test calls
  eagerly; rule 7)
- #7125 (the same helper shape in a `tests/*.rs` integration target)
- #7265 (`ManifestInventory` carries cargo metadata `test = false` so a
  skipped `[[test]]` is not `HarnessEnabled`, including `tests/../tests/`
  path spellings)
- #7266 (`ManifestInventory` skips a `[[test]]` whose `required-features`
  are unmet under cargo defaults; the same target stays live when those
  features are default-enabled)
- #18800 (an assertion in the one `match` arm through which a test can finish
  is on the eager path; rule 1)
- #11810 (field assertions refuse a selected local literal macro export
  imported through `#[macro_use]`, preserving existing benign imports)

Linked PRs:

Support-tier impact:

- No tier change. A Rust `return_value` finding can now read `exposed`
  when a related test pins the owner's whole return value through a call
  that names the owner. No new language or surface is claimed.
  [docs/status/SUPPORT_TIERS.md](../status/SUPPORT_TIERS.md)

Policy impact:

- None. No new CI gate or production process surface. The matched runtime integration
  test has one allowlisted test-only process-launch site for compiling/running the
  fixed fixture subjects.

Shared physical modules compiled by several targets do not inherit the
representative role parent's assertion binding. Existing assertion admission
must hold across every resolved target context. The shared effect-family gate,
including its effect-only live-duplicate exception, also governs direct
collection matching and strength so a refused assertion cannot restore credit
through a second observation path. Standard assertions retain their existing
operand and binding requirements.

## Problem

A Rust `return_value` probe confirms its discriminator only when an
assertion shares an identifier token with the changed expression. A test
that pins the owner's exact return value through a call of the owner shares
no such token. The OSS replay of tokio-rs/bytes 7930d93 changed
`Buf::try_get_int`'s tail to `Ok(sign_extend(self.try_get_uint(nbytes)?, nbytes))`.
The commit's own test `assert_eq!(a.try_get_int(3), Ok(-1))` kills every
mutant of that line, and ripr reported `weakly_exposed` with "Discriminator
unconfirmed".

A lexical "the assertion calls something named like the owner" rule is
wrong in three shapes, each of which an earlier candidate credited:

1. An associated function `T::name` next to a same-named free function
   `name`: a bare `name(..)` in a test names the free function.
2. A trait default method whose receiver's impl overrides it: the call runs
   the override, not the default.
3. An input that leaves the owner through another return path: with
   `Ok(g(x)? * 2)` changed, `assert_eq!(f(-1), Err(E))` observes the `?`
   exit and never evaluates the changed `Ok(..)`.

## Behavior

For field construction, a plain crate-root `#[macro_use] extern crate` that
selects the assertion name withholds its assertion credit when every resolved
consumer placement binds the same selected local library and that library root
contains a literal unconditional `#[macro_export] macro_rules!` declaration of
the name (#11810). The source crate identifier, dependency rename, library name
and library path decide that binding; the extern crate's local alias does not.
Exactly one plain `macro_use` selector is supported on that import.
The refusal names the import and export location. It retains the existing
analyzer-limit classification because the imported macro's behavior is not
expanded. It supplies no functional or protection evidence.

The same import is no ambiguity for a name that the selected local library
cannot hand over (#23184). ripr reads every `.rs` file in the library's
directory for that, whether or not the run indexes it. The import keeps its
refusal when one of them exports a macro of that name, when the crate root
imports it, in private too, or when a module whose items a glob carries to the
root imports it with a visibility. It also keeps it for such an import by glob whose path does
not lead, step by step from the importing module, to modules or enums that the
package declares without a `cfg` (`std`, `core` and `alloc` excepted); for a
macro called where an item stands, unless ripr reads its body in the package
or it is a macro of the standard library or one of the registry macros
`bitflags!`, `cfg_if!`, `lazy_static!` and `pin_project!` (`pin-project-lite`);
and for a package that exports a procedural macro, holds a `#[path]` or an
unread `include!`, or does not parse. What a foreign derive, attribute or
macro called inside a function writes is not read
(`macros_of_a_workspace_crate_leave_the_assertion_alone`,
`a_crate_that_may_hand_over_the_assertion_keeps_the_doubt`).

This witness enters the existing retained field-blocking rank and per-test
query, so an earlier foreign glob cannot mask it. Withheld or incomplete scans
remain blocking; a missing export witness clears no ambiguity by itself.
The unchanged standard-alias, non-assertion proc-macro and glob-only field
contracts remain. This bounded refusal does not establish that other external
macro imports are safe: registry/git sources, conditional/generated exports,
nested-module exports, reexports, ambiguous consumer placement and library roots
larger than 256 KiB are outside the witness. Selected-snapshot source reads do
not turn ignored dependency files into production subjects or bypass the native
output-set input boundary.

An unchanged-file index reuse refreshes this auxiliary manifest/export authority
and its dependent assertion-site memos without reparsing or changing source roles.
An exporter or selected manifest edit can therefore add or revoke this refusal
even when the supplied indexed Rust files stay byte-for-byte unchanged.

The bounded provider-backed proptest profile in RIPR-SPEC-0117 (#10839) may
supply a generated test with a receipt for an ordinary-assertion interpretation.
Only the exact generation-owned TestFact borrows that short source and its line
mapping. Its provider, Cargo registration, source/configuration and callback
failure premises are proved before registration; ordinary owner/operand and
discriminator rules below still apply. This does not add `prop_assert*` to the
non-returning trusted macro set or establish model/helper failure propagation.

An `assert_eq!` confirms a `return_value` probe's discriminator (or an
`error_path` probe's, for a changed early `return Err(..)`; rule 3) when all
of the following hold. Each rule fails closed: when ripr cannot establish it,
the owner-specific pin is refused. Before either the pin or token matching
can supply any return-value oracle credit, bare `assert_eq!` assertions pass
the same execution/macro-context admission below. A refused context contributes
no observation, oracle kind, strength, or discriminator; its related-test row
remains visible with no oracle. If no admitted oracle remains, existing stage
combination produces `reachable_unrevealed` with Observe `no` and Discriminate
`no`. Here `no` means no statically established oracle, not proof that a test
can never execute. Other owner-specific pin failures retain the existing token
rule only for an assertion whose context was admitted.

The same execution/macro-context admission applies to `assert_eq!`, `assert_ne!`,
`assert!` and their `debug_` twins (bare or `std::`/`core::` qualified) for
`side_effect` and `call_deletion` probes (#8927, #8983). Calling the changed
owner before `return`, a literal-false block or an uncalled closure establishes
reach without establishing that an assertion inside the skipped context runs.
Refuse that assertion through the shared admission decision and retain the
SPEC-0197 refusal note with its actual macro name. An independently admitted
effect assertion in the same test still supplies its existing observation and
discriminator; a refused sibling does not remove it. This does not change effect
identity, propagation or observer matching.

A test that a default `cargo test` never runs lends no assertion to any probe
family on the diff path (#21248). The shared admission refuses every assertion
of a test that carries `#[ignore]`, bare or reason-bearing, or a `cfg_attr` that
applies `ignore` under a predicate known true in a test build. The attribute is
read from the test's own attributes, so its position among them, an earlier
`#[should_panic]`, an attribute macro on the test or a gated `mod` declaration
around the file does not hide it. The admission also refuses when the shared
execution scan names a `cfg` no test build satisfies on the test or on an
enclosing inline item. This holds whatever the assertion macro and whatever
the family: before this rule a match-arm `assert_eq!` read only its macro
binding, and an `assert!(matches!(..))` or `assert_matches!` on a constructed
field took no execution admission at all, so both credited `exposed` from a
test that cannot fail. The refusal reads as the other execution refusals do
(observation `rust_assertion_context_unestablished`, the note naming the
attribute), and the test stays a related test. `#[should_panic]` alone is not
such an attribute: the test runs, and the family rules above read it. Not
covered, and kept at their earlier reading: a never-built gate the scan
reaches only after another refusal (an unreadable macro in the test body, a
`#[should_panic]` on the test), a never-built gate on an out-of-line `mod`
declaration (`#[cfg(not(test))] mod tests;`), an unknown `cfg` atom (also as
a `cfg_attr` predicate, `#[cfg_attr(not(miri), ignore)]`), the raw spelling
`#[r#ignore]`, and never-built gates in the repository-exposure report. That
report already withheld grip under a literal `#[ignore]`; it now reads a
`cfg_attr` that applies `ignore` the same way, through the shared
outcome-settling attribute rule. An attribute that only spells the word
(`#[doc = "ignore"]`) is neither the refusal nor the attribute its note names.
An ignore written before an `rstest` `#[case(..)]` attribute applies to that
case alone, and one after the last case applies to every case, so the rule
stands aside unless an ignore follows the last case or each case has its own
ignore before it; a test with one ignored case and one running case keeps its
earlier reading.

Return/error `assert!(matches!(..))` oracles also take the shared execution
and macro-context admission before token or variant matching can credit them.
Ignored tests, including reason-bearing ignores, and expected-panic tests with
an additional fallback panic cannot lend strong evidence. A provably inactive
`cfg_attr` keeps the matches assertion's execution available. A sole bare
`assert!(matches!(..))` under `should_panic` keeps its conservative reading when
the actual free owner directly returns a unit error variant, its inputs are
literal strings, its matches pattern is an unguarded unit error variant, and
the returned enum passes the existing declared-variant and expansion admission
and has no non-plain
destructor. A named `should_panic(expected = ...)` additionally requires a custom
string-literal assertion diagnostic without formatting that contains the expected
text; implicit, formatted or mismatched diagnostics remain unresolved. Its inverted success condition
can distinguish two results. Other owners, arguments or destructors may supply
an independent expected panic; unresolved cases withhold credit as an analyzer
limit. The attribute alone does not establish a missing discriminator. This
execution admission
does not grant a new value pin or resolve the existing undercredit of inverse
expected-panic variant checks. The existing `assert_eq!` outcomes are unchanged.

An effect oracle whose fact text is a compound statement rather than the macro
invocation (`loop { break; assert_eq!(..); }`, a labeled block, a `macro_rules!`
body, a cfg-dropped `let`) names no invocation to admit, so it is gated by the
assertion macro it contains and refused. The oracle's macro path must be the
start of its text (optionally `std::` / `::core::` qualified); a one-line
`if <macro-cond> { assert_eq!(..); }` (`if matches!(..)`, `if !cfg!(test)`,
`if cfg!(any())`, `if vec![..].is_empty()`) begins with a prefix token, so it is
compound and takes the same gate rather than reading as a plain macro path.
More generally an effect oracle is ungated only when its text starts with an
`assert_eq!` / `assert!` invocation; any other leading shape (`matches!(..) && { A }`,
`!true && { A }`, `cfg!(..).then(|| { A })`) is compound and gated by the
assertion macro in its tail. A root `loop` or `while true` that no `break` leaves, and a
root `std::process::exit` / `abort` call, end the test like an earlier `return`, for every
family that reads this admission. A `break` leaves the root loop only when it belongs to
it: an inner loop's unlabeled `break`, one in a closure or async block, or a labeled
`break` naming an inner loop or block does not. The process exit may be spelled in full
(`std::process::exit`), through an imported module under any name (`use std::process;`,
`use std::process as quit;`) or as an imported leaf (`use std::process::exit;`); a
file-wide `use` is read, so an over-match only withholds credit. The process exit, or a
`panic!`-family macro, also ends the test when it sits in an operand that runs whenever
its root statement does (#19988). That covers a tuple or array element, a call or method
argument or receiver, a struct field, a cast, unary or reference operand, and a
non-short-circuit binary operand: `let _s = (1, std::process::exit(0));`,
`g(std::process::exit(0));`, `let _m = 1u32.max(std::process::exit(0));` and
`let _s = S { a: panic!("x") };`. A closure, the right side of `&&` / `||`, an
`[x; n]` repeat or a branch keeps the operand optional. The text-based predicate oracle
reading still reads such a test's assertion, so the predicate family reads
`weakly_exposed` there instead of `reachable_unrevealed`. A boolean `assert!` /
`debug_assert!` takes the same admission for `return_value`, `match_arm`, `side_effect` and `call_deletion`, so one in a dead
context (after `return`, in an uncalled `fn` or closure, `if false`, `loop {}`,
`cfg!(any())`) no longer credits (#10389). The one exception is an operand that
nests only a known pure comparison macro (`approx_eq!` from `float_cmp`;
`relative_eq!`, `abs_diff_eq!`, `ulps_eq!` from `approx`), imported by name, in a
plain `#[test]` whose function has no other refusal: ripr does not expand
third-party macros, so that nesting alone keeps the `return_value` credit. Any other
nested macro, a local `macro_rules!` of that name, or an operand holding an exit
token withholds it.

Residual fail-open contexts. The admission is a syntactic reading, not a control
flow proof. These contexts still credit a plain `assert_eq!` / `assert!` as
`exposed` for `side_effect` and `call_deletion` (non-blocking, disclosed by
review of #8934; tracked with #8983 unless a separate issue says
otherwise):

- A non-root divergence before the assertion, such as `{ std::process::exit(0); }`
  or `if true { loop {} }`. Only the body's own statement list is read.
- A `loop` whose only `break` sits behind a condition that never holds
  (`loop { if false { break; } }`): any `break` that belongs to the loop counts as
  an exit.

Reachable-oracle preservation (#8927, review of #8934). A `std::` / `core::`
qualified `assert!` is admitted exactly like a qualified `assert_eq!`: the root
must be provably unrebound and the invocation on an eager path, so an unconditional
`std::assert!(.. == Vec::from([..]))` keeps its `weakly_exposed` effect credit,
while the same assertion after `return`, in a literal-false block or in an
uncalled closure is still refused. Identical assertion spellings on one line
(`assert_eq!(..); return; assert_eq!(..);`) share one admission key: the key is
admitted when some invocation of it provably runs and refused when none does, so
the first assertion keeps its `exposed` credit and a pair that cannot run
(`return; A A`) stays uncredited. A dead copy beside a live one adds no credit the
live copy does not already carry. This live-duplicate exception applies only to
effect families; the return family retains its ambiguous-coordinate refusal.

Compound oracles, including an invoked macro that swallows an assertion in its
arguments, take the context gate above. When the retained compound text does not
establish the assertion macro's identity, refusal provenance and Human guidance
refer to the assertion generically rather than naming its outer macro.

The admission also over-refuses, failing closed and matching the return family:
qualified `std::` / `core::` assertions whose arguments contain a nested `vec!`
(or other macro) read `static_unknown` even in direct position, and `if true { assert_eq!(..) }`,
a called nested fn, a conditional `return` before the assertion and a called
closure containing `return` are uncredited. These are missed advisories, not
wrong credits.

1. Oracle shape. The assertion is one plain `assert_eq!`, or that
   `assert_eq!` qualified through a `std` or `core` root (`std::assert_eq!`,
   `::core::assert_eq!`) when the root cannot be rebound (#7857). The test's
   real file (for a generated test, the file holding the invocation) has no
   module, import or `extern crate` rename with the root's name, no
   item-position macro call, no `#![no_implicit_prelude]` and no glob import
   other than `self::*` or `super::*` inside an inline module; and the root
   passes the proof targeted call syntax uses: the package manifests bind no
   dependency to the name, and every file on the test's module path keeps
   the root available (no `#![no_std]` without `extern crate std`). Never
   `assert_ne!`, `debug_assert_eq!`, another drop-in or crate-specific
   qualified `assert_eq!` (except `pretty_assertions::assert_eq!`, below) or
   a `*_assert_eq!`. `pretty_assertions::assert_eq!` called by path (#19683)
   counts on the same terms as `use pretty_assertions::assert_eq;`: the file
   has no module, import, `extern crate` rename or item-position macro call
   that could bind the root, and no glob import; and the crate name passes
   the manifest check below. When the test's body names the crate, every
   path-qualified `pretty_assertions` assertion the file calls must pass
   that check, not only the credited one, because an unverified one may
   expand to an early return; a call in another test does not affect a
   test that never names the crate. Any mention in the body counts as naming
   it, a comment included. A macro definition's body is tokens the
   check cannot read as calls, so a file whose `macro_rules!` or `macro`
   definitions name the crate admits no path-qualified call, and a test
   written by a macro, a property block and a doc example (which has no
   manifest check of its own) stay refused. So does a path-qualified call
   in a check helper: only a test's own body is read this way.
   `tokio::join!(..)` and `tokio::try_join!(..)` in a test's own body do not
   refuse the assertions after them (#20595): both poll their operands and
   yield the outputs. The file has to keep the `tokio` path as it does for
   `tokio::spawn`. An operand that spells `return`, `break`, `continue` or
   `yield`, or a `?` in an `async` block or a closure, refuses. Which output a compared name holds is not
   followed, so an assertion on the outputs is no pin.
   `tokio_test::assert_ready!(..)`, or the name imported from there, does not
   refuse the assertions after it either. One around it is read when the whole
   compared operand is `assert_ready!(task.poll())`, the other is a constant,
   and `task` is bound once, to `tokio_test::task::spawn(f(..))`. Any other
   operand that holds the macro refuses. Its oracle kind is exact-value,
   whole-object or `exact_error_variant`, on a line
   inside the test's own body (or borrowed from a check helper under
   rule 7), in a test without `#[should_panic]`. The
   test's outer attributes admit only `#[test]` and the `serial_test` locks
   `serial`, `parallel`, `file_serial` and `file_parallel`, which run the
   body unchanged, and only with no arguments or bare lock keys;
   `inner_attrs`, `crate`, `path` or any other argument shape refuses it.
   No assertion is credited when every crate that compiles the test is a
   library or binary with `harness = false` in its manifest (#23344): Cargo
   builds it without libtest, so a plain `#[test]` runs only if the crate
   brings a runner, which the manifest does not show. The reason names the
   setting.
   A bare `#[test]` is libtest's only while nothing rebinds `test` (#6749): a
   `use` in the test's module (or, through `use super::*`, an enclosing
   module of the file, however many `super` levels up) that binds the name
   `test`, renamed or not, or an `extern crate .. as test`, refuses the pin.
   A macro-generated test is judged by the whole file: any such binding
   anywhere in it refuses. A glob of a crate outside the workspace is already
   refused by the macro-binding authority. A glob of the workspace's own
   crate or modules is not seen into, nor is an enclosing module in another
   file; a `pub use` rebinding `test` behind either is outside what the
   file shows.
   Resolution reads the test's own module item list. A bare lock needs a
   direct `use serial_test::<lock>` item there (optionally renamed, `r#`
   normalized) and no other `use` binding the same name; imports in function
   bodies, sibling modules, globs or macro token trees bind nothing. Both
   forms need `serial_test` in that module to be the crate: the module binds
   no local `serial_test` (`mod`, `use .. as`, `extern crate .. as`), holds no
   item-position macro call, carries no attribute on a direct item other than
   built-ins, std derives and resolved locks (`cfg_attr` and any other
   attribute or derive macro could emit a module), and imports no glob except
   `super::*` into an enclosing in-file module that meets the same rule.
   That whole rule is skipped for a crate whose name no source of the
   workspace gives to anything else (#23036). A module that shadows the
   crate has to write its name, so without a `mod`, an item, a rename, an
   import (`use x::tokio`), a macro body or macro argument that does, no
   derive, macro or glob of the workspace can bring one in, and a derive
   from another crate beside the test does not void it. Files that an
   `include!` of a literal path pastes are read too. The same holds for
   every crate below. An unrelated item of this name that a macro of another
   crate emits, or that a glob brings, does not compile beside the attribute:
   rustc reports the name as ambiguous (E0659). Generated code outside the
   repository, and a manifest `package = ..` rename that points `serial_test`
   at another crate, are outside what source can show. An
   `async fn` test is admitted only under `#[tokio::test]` (#5040) (never a bare
   `test` imported from tokio), which runs the body to completion
   on a fresh runtime and fails the test when it panics, as libtest does for a
   plain body. `tokio` must be the crate in the test's module under the same
   rule as `serial_test` (a module using both crates' attributes must hold
   for both at once), and its arguments may only pick the runtime:
   `flavor`, `worker_threads` and `start_paused`, each `= literal`;
   `crate = ..` swaps the runtime path and `unhandled_panic = ..` changes what
   a panic does, so they refuse. The same completion rule applies under
   `#[async_std::test]` when `async_std` is the crate in the test's module and
   the attribute carries no arguments (#5040), and under `#[actix_rt::test]`
   and `#[actix_web::test]` on the same terms (#14073): the exact
   crate-qualified path, the crate not rebound in the test's module, and no
   arguments (`system = ..` swaps the runtime). `#[test_log::test]` (#14211)
   runs the unchanged body after installing a logger: it is admitted bare on a
   sync `fn`, or as exactly `#[test_log::test(tokio::test)]` on an `async fn`,
   with neither `test_log` nor `tokio` rebound in the test's module.
   Since #23339, and in place of "never a bare `test`" above, a bare `#[test]`
   is the attribute of one of these crates, on the same terms, when the test's
   module imports exactly that `test`: `use test_log::test;`,
   `use tokio::test;`. The import must be the only item of the module
   that binds `test`, carry no attribute and rename nothing.
   `#[tracing_test::traced_test]` (#14213) installs a subscriber and enters a
   span before the unchanged body: it is admitted by its crate-qualified path,
   or by the bare name bound by one unrenamed `use tracing_test::traced_test`,
   with no arguments and the crate not rebound. An `async` owner's return value is then read
   through one trailing `.await` on its call (`assert_eq!(total(&[1, 2]).await,
   3)`). Its bare call is a future and refuses; a sync owner's `.await` awaits
   a future it returns and stays refused. A sync `fn` under `#[tokio::test]`
   does not compile and refuses.
   A plain `#[test]` reads the same value through a test-local polling
   helper (#9478): `assert_eq!(block_on(total(&[1, 2])), 3)`, where `block_on`
   is a function in the workspace whose whole source is one generic
   `fn block_on<F: Future>(fut: F) -> F::Output` that pins its argument,
   builds a `Context` over `Waker::noop()` and loops returning the output of
   `poll` once `Ready` (an `if let` or a `match`, with `std::`/`core::` path
   spellings). Every function of that name must be such a helper, and the
   operand must be exactly `block_on(<owner call>)` with the owner `async`.
   The call's binding must resolve to that free function through the existing
   free-call identity gate, with no local, pattern, import or macro shadow.
   Primitive names (`Future`, `pin!`, `Context`, `Poll`, `Waker`) must be
   canonical `std`/`core` paths or explicit imports in the helper's own
   enclosing scopes, with unbound standard roots. Counterfeit primitives,
   unsupported globs/aliases and item expansions refuse. An exact same-file
   `super::*` may deliver a verified parent primitive import. Competing
   `as_mut`/`poll` definitions, nonstandard/opaque imports (including anonymous
   trait imports), or opaque attribute expansion in the helper's source
   ancestry leave method dispatch unresolved and refuse. Associated-item
   macros are item expansion too; only expression/statement macro contexts
   are admitted by this source closure. Every admitted `std`/`core` import
   must also have a verified root, even when the helper uses the other root. These are conservative
   source-wide refusals; unrelated declarations can withhold credit.
   An assertion
   borrowed from another check helper does not supply this polling pin;
   its wrapper's scope is unresolved. Existing direct `.await` gates are
   unchanged, including when an unrelated binding shares a helper's name.
   Any other statement, a second argument, a changed output, an attribute, a
   method on the result or a different executor (`futures::executor::block_on`,
   a runtime's `block_on`) supplies no polling-helper pin. Existing
   unresolved-executor limits remain applicable: a bound expected value
   isolates `rust_indirect_owner_call_unresolved` (RIPR-SPEC-0240), while a
   literal expectation can select `rust_framework_oracle_unresolved` first.
   An assertion inside an `async` block keeps the async-context refusal below,
   except the one `async` block that is the only argument of
   `tokio::spawn(..)` chained directly into `.await.unwrap()` or
   `.await.expect(..)` (cluster 12a, #6578): the awaited `JoinHandle` yields
   the task's panic as a `JoinError`, which `unwrap` re-raises on the test
   task, as a joined thread does below. The test must be a `#[tokio::test]`
   admitted above, and the file must hold no item, binding or alias named
   `tokio` or `spawn`, no `use` in the file may bring in a glob or a
   `tokio` or `spawn` path other than the crate's own `tokio::..` (a `use super::*;` inside an inline `mod` is fine), an
   `expect` message must be a literal (it runs before `expect` does), and
   the block itself holds no `return` or `?` (they would skip the assertion,
   and the closure escape gate does not read `async` blocks). One
   `let handle = tokio::spawn(..);` may bind the handle first, when a later
   `handle.await.unwrap()` or `.expect("..")` that every run of the test
   reaches is the only other mention of that name in the test (#20595); a
   detached task, a handle nothing awaits, an
   `.await` whose result is dropped or converted (`.ok()`, `let _ =`), and
   any other spawn function stay refused. In a synchronous test, the one
   `async` block that is the only argument of a crate-qualified `block_on`
   free function is admitted too (#14106): `futures::executor::block_on`,
   `futures_executor::block_on`, `tokio_test::block_on`, `pollster::block_on`,
   `smol::block_on`, `async_std::task::block_on`,
   `futures_lite::future::block_on` and `async_io::block_on` (#17398) each
   poll the block to
   completion on the test thread before the call returns, so its panic is the
   test's own. The file must hold no item, binding or alias named like the
   path's crate, under the same `use` rule as `tokio::spawn`, and the block
   itself holds no `return` or `?`. A bare or partially qualified `block_on`
   (a test-local helper or any crate may define the name), a method
   `block_on` on a runtime value, a second argument, a block nothing polls,
   and a `block_on` inside an `async fn` test stay refused. This admits the
   block's assertions; it supplies no polling-helper pin for an owner future
   passed to the executor directly. An `#[rstest]` case table is admitted
   (cluster 12a, #6578): rstest runs the body once per `#[case(..)]` row with
   the row's values bound to the parameters, so
   `assert_eq!(scale(input), expected)` under `#[case(2, 4)]` pins the owner
   as `assert_eq!(scale(2), 4)` does, and the static contradiction fold
   (#6026) folds each row with its own literals, so one wrong row
   contradicts the whole test. `#[rstest]` (or `rstest::rstest`, or a bare
   `rstest` bound by one explicit, unrenamed `use rstest::rstest`) takes no
   arguments and appears once; every parameter is an identifier binding (`mut`
   allowed, no `ref` or `@` pattern) carrying exactly `#[case]` or no
   attribute at all; every row follows `#[rstest]` and holds one value per
   `#[case]` parameter, each a non-string
   literal, `-literal`, `true` or `false` (a string literal reaches the
   parameter through `FromStr`, which runs user code). A parameterless
   `#[rstest]` with no rows runs its body once, like `#[test]`. An unmarked
   parameter is a fixture: rstest fills it once by calling the same-named
   `#[fixture]` function before the body runs (a missing fixture does not
   compile). A fixture may be the owner call's argument or its receiver, and
   a receiver parameter `[mut] name: T` is typed by its annotation `T`, as
   `let name: T = ..;` is, provided nothing in the body rebinds the name.
   A fixture never supplies the expected value: the fixture body sits outside
   the test and may call the owner. In a test with a fixture, an expected
   operand that names a fixture parameter, or any name the body binds (a
   `let`, closure, `for` or match binding, which may hold a fixture value
   through an assignment or mutation, a rebound `#[case]` parameter
   included), refuses; unrebound `#[case]` parameters and names bound
   outside the test pass. A test with a fixture lends no check-helper
   assertion: the helper's expected value is its own parameter, which the
   test may fill from a fixture. A generic test (type parameters or a `where`
   clause) refuses, since rstest may infer an annotated type parameter from
   the fixture (cluster 12a, #6578). `rstest` must be the crate in
   the test's module under the `serial_test` rule, jointly with the other
   trusted crates; its `#[rstest]` and `#[fixture]` attributes, and a case
   row on a function whose `#[rstest]` above it consumes the row, count as
   emitting only items named after the function they decorate, so a function
   named after a checked crate refuses. A bare `#[case]` anywhere else, or in
   a module whose `use` binds `case`, is an unknown attribute macro. A computed row value (which could
   call the owner), `#[rstest(..)]` arguments, and parameters carrying any
   other attribute (`#[values]`, `#[from]`, `#[with]`, `#[future]`,
   `#[by_ref]`, `#[files]`) refuse, as do a `mut` `#[case]` parameter (the
   body may reassign it, `expected = want;`, which no binding scan reads)
   and an `impl Trait` parameter (an anonymous type parameter rstest may
   infer from a fixture). Every other attribute (`ignore`,
   `timeout`, other async runtime tests, other parameterizing macros such as
   `test_case`) and every inner attribute refuses the pin. The
   parser must match the exact indexed function body and the assertion's
   line/text identity uniquely. Identical same-line invocations fail closed.
   The test itself must have item ancestry through modules/item lists to the
   source file, never an enclosing function, block, closure or impl. Module
   outer attributes and module/source-file inner attributes must establish
   availability in a test build. The existing `cfg_predicates` owner evaluates
   `test = true`, `all`/`any`/`not` and nested `cfg_attr`; `all()` is true and
   `any()` false. Feature/target/custom atoms remain unknown and cannot grant
   credit. The exception for an owner and test compiled only under the same
   refused declaration is #14463's shared gate (RIPR-SPEC-0240). Ordinary
   lint/doc attributes and definitely enabled forms such as
   `cfg(test)` or `any(test, feature = "unknown")` remain supported. Raw attribute
   heads (including raw introduced attributes) remain unestablished; refusing
   them does not alter the cached source-role classifier. Malformed
   operands are not silently discarded. Existing module-provenance edges bind
   out-of-line parents to their indexed source and declaration coordinate;
   missing, unresolved or include-only provenance cannot establish that context.
   The assertion must lie on an ordinary statement/block/initializer path,
   without conditional, async, const, labeled, nested-item, attributed-node
   or prior root-return context. Root returns after the actual assertion execution
   point do not defeat it. For a bound closure, use the invocation position, not
   its earlier definition. A `return` or `?` in a closure refuses the assertions
   that closure holds and no others: it leaves the closure, not the test (#23518,
   `an_exit_of_another_closure_leaves_the_credit`).
   A non-async zero-argument closure is supported
   only when immediately invoked, or when its immutable simple binding has
   exactly one reference in the entire function: a subsequent zero-argument
   call in the binding's same live statement block. Both the binding and call
   must have an ordinary statement path to the test. Aliases, mutation, rebinding,
   conditional calls, deferred calls and nested closure chains are unknown.
   A `match` arm body is on the path only when the test cannot finish through
   any other arm (#18800). A `match` is exhaustive, so some arm runs; when
   every other arm's whole body is `panic!`, `todo!`, `unimplemented!` or
   `unreachable!` (alone, or alone in a plain block, with no `return`,
   `break`, `continue` or `?` in its arguments), a test that passes took this
   arm, as the first iteration of a `loop` body runs. The assertion then
   reads as a top-level one and keeps its full strength; a weaker class would
   misstate a check that provably ran. Every other arm shape stays refused
   as "a `match` arm" (`None => {}`, `return`, an unlisted call, a
   conditional panic), like an `if` branch or a `for` loop that may run zero
   times. The arm that holds the assertion must also have no guard, no
   attribute and a head that binds no name: `Some(amount)`, `(Some(amount),
   _)`, `ref amount`, `amount @ ..` or a record shorthand introduces a new
   binding that shadows an owner result of the same name, so its body
   observes a different value. An uppercase-initial identifier with no
   sub-pattern reads as a unit variant or constant. Nested `match` arms
   apply the rule at each level, and each arm on the path must pass it.
   Limit: a panicking sibling arm makes the test fail for a different reason
   than a wrong owner value; the pass that reaches the assertion is what the
   rule reads.
   A spawned thread's closure counts only where its panic reaches the test
   thread (#6966): the plain closure is the only argument of
   `std::thread::spawn(..)` chained directly into `.join().unwrap()` or
   `.join().expect(..)`, or of `s.spawn(..)` where `s` is the sole parameter of
   the nearest enclosing closure, that closure is the only argument of
   `std::thread::scope(..)`, and the spawn is either a bare statement (the
   scope re-raises an unjoined thread's panic) or carries the same join chain.
   As for a task, `let handle = std::thread::spawn(..);` may bind the handle
   first when the joining statement is the only other mention of its name
   (#20595).
   The closure `std::thread::scope` runs is itself on an ordinary path: it is
   called once on the test thread and its panic propagates. A `::thread::`
   path names an extern crate, so it never matches. A bare `scope(..)` or
   `spawn(..)` (#8999) matches only when the function's own module holds
   exactly `use std::thread::scope;` (or `spawn`) with no rename or list form,
   and nothing else in the file is named `scope` (`spawn`) or ends a `use` in
   that name; a local function, another import, a rename or an import in a
   different module stays refused. Names are not
   resolved, so the test's file refuses when it holds an item, alias or
   binding named `std` or `thread`; an `extern crate thread;`; a `use` ending in `std` or `thread`
   other than exactly `use std::thread;`, or a `self` in a `use` list under
   a `std` or `thread` prefix; a glob `use` other than `use super::*;`
   inside an inline module (at the top of an out-of-line module file it
   globs a parent in another file);
   `use`, `mod` or `extern` inside macro tokens; `include!`; or an item- or
   statement-position macro other than a std statement macro (`println!`,
   `assert_eq!` and the like). A `thread::` path also needs
   `use std::thread;` directly in the test's own module. Residuals: a bare
   scoped spawn followed by a diverging call in the scope body
   (`std::process::exit`), an
   attribute or derive macro that emits such an import, a cfg'd-off
   `use std::thread;` beside an extern crate renamed `thread`, a `#![no_std]`
   root aliasing `std` in another file, and a `#[macro_use]` macro from
   another file that reuses a std statement-macro name (`assert_eq!`) to emit
   one. Only a whole `use std::thread;` counts as the import; the same path
   nested in a list (`use crate::fake::{std::thread};`) refuses. Detached threads, bound handles,
   and joins whose result is dropped or converted (`.ok()`, `let _ =`) stay
   unknown.
   A closure handed to a function of the same file counts in place (#9080)
   when that function does nothing but run it:
   `fn scope<F: FnOnce(&())>(f: F) { f(&()) }`. The closure is the call's only
   argument, and the callee is a bare name. The function takes one parameter,
   carries no attribute, is neither `async` nor `unsafe`, and its whole body is
   one call of that parameter whose arguments are literals, tuples or
   references to them. It sits in the test's own module, or in the inline
   parent module when `use super::*;` is the only glob import. The name is
   declared once in the file, no `use` ends in it, the test holds no glob
   import of its own (one in a block wins over the items around the test),
   and no item- or
   statement-position macro other than a std statement macro could declare it
   again. Limit: a runner in another file (`tests/common/mod.rs`, another
   crate), one that does other work around the call, and an iterator's
   `for_each` over a range stay refused, so a test that does check the change
   there still reads as a gap.
   Non-empty array loops (#5328, widened by #14116): the body of an
   unlabeled `for` loop is on the path when the loop's iterable is a
   non-empty array, so its first iteration runs. The array is written inline
   (`for r in [..]`, `&[..]`) or bound once by a plain immutable,
   unattributed `let`, `const` or `static` in the statement list that holds
   the loop, whose name
   (raw `r#` spelling included) has no other token in the test (no
   shadowing, mutation, alias or second use). No attribute may appear
   anywhere in the rows, since a `#[cfg]` can remove every element. A row
   that holds a loop, or a call naming a process exit (a last segment
   `exit` or `abort`, or any path through `process`), may end the test
   before the loop starts and refuses. Other calls in a row run before the
   loop as a call in a statement before the assertion does, and a panic
   there fails the test. An alias of a process exit in a row is not
   recognised, as in a `let` initializer. The rows may also be written
   `vec![..]`, and the array, slice or `vec!` may be read with a plain
   `.iter()` or `.into_iter()`, which yield every row (#21476). Repeat
   arrays (`[r; n]` and `vec![r; n]`, whose count may be zero), any other
   method (`.skip(1)`, `.filter(..)`), a part of a table (`rows[1..]`), a
   table in an item outside the test function and any other iterable may be
   empty or hide their length and stay refused. Rows written or read in one
   of the #21476 forms (a `vec!`, a borrowed `let`, an item, `.iter()`,
   `.into_iter()`) are accepted only where every check sees each row as it is
   written: the loop is in no other loop or closure, its pattern binds the row
   or its fields (`&` in front allowed), its body holds no `break`,
   `continue`, `return`, `?`, branch, inner loop, closure, `&&` or `||`, and a
   row name is only passed to a check or to one call in it (`f(a)`, `f(*a)`),
   by field (`f(row.0)`, #23002) or taken apart by a `let`, not converted
   (`f(g(a))`). A `break` or
   `continue` anywhere in the loop before the assertion refuses any table, as
   for `loop`.
   Non-empty literal ranges (#17829): the loop's iterable may also be a
   range written as two integer literals that holds at least one value,
   `a..b` with `a < b` or `a..=b` with `a <= b` (`for base in 1..36`).
   A bound may carry one leading `-` and a type suffix, and the whole range
   one pair of parentheses. The range operators on integer literals always
   build the core range types, so no item in scope changes the iteration.
   An empty or reversed range (`0..0`, `5..3`), a missing bound, a bound
   that is a name, a constant, a call or any other expression, a `char` or
   float bound, an attribute on the loop or the range, and a range adapter
   (`(0..n).rev()`, `.step_by(..)`) stay refused. The loop's names are
   never constant rows: ripr does not enumerate the range, so an expected
   operand naming the loop variable or a `let` in the body is refused as
   for rows that are not constant. For the same reason such a name confirms
   nothing by its spelling: with `let ages = vec![40; n];` inside
   `for n in 1..10`, the test's `ages` is not the `ages` of a changed
   `ages.iter()..` in the owner, so a changed-expression word equal to a name
   bound by the loop or inside its body is left out of the token match for
   that test. This admits the assertion's
   execution only; every other rule still applies to it.
   An operand varies when it reads the loop variable, a name the body binds
   from it, a `mut` local that outlives an iteration, or one written beside
   such a name. The owner pin admits a varying operand only for an
   `assert_eq!` on one direct owner call whose arguments fold from the loop
   variables, and only when at some value of the ranges the owner folds to
   different results before and after its one changed line. So
   `for x in 0..2 { assert_eq!(half(x), 0) }` pins nothing for `x / 2` to
   `x / 3`, and `for x in 4..5 { assert_eq!(half(x), 1) }` does. An unread
   argument, a rebound loop variable, or a `break`, `continue`, `return` or
   `?` in the body gives no value. No shared name confirms a varying operand,
   and no other route confirms it except for a deleted call, which is noticed
   whatever value it would have written. A helper called with a varying
   argument lends no input.
   Literal-row honesty (#19523): a nested block (a `for` row body, an `if` arm,
   an inner block) refuses every invocation it encloses when it declares an
   item able to rebind the invoked callee: a glob `use`, or a `use`, `fn`,
   `mod`, `const`, `static`, `struct`, `extern crate` or macro item binding the
   callee's identifier or its path's first segment (after `r#` normalization)
   or aliasing it, or a macro-expanded item. An unrelated item refuses nothing, nor does `use
   super::over;` in a tests module whose parent declares `fn over` and which
   binds the name no other way. A root statement that always leaves the test
   (`panic!`, `unreachable!`, `todo!`, `unimplemented!`, `Err(..)?`, a process
   exit) or calls by name (`f(..)`, `(f)(..)`, `m::f::<T>(..)`; not a variable,
   value or method so named) a same-file function that exits the process at its
   top level, directly or by a top-level call of another such function, refuses
   every later invocation; an exit some path can skip (one branch, a closure or
   nested function) does not count. A root `?` on a name bound once, immutably,
   to an always-failing value (`let r: Result<(), &str> = Err("x"); r?;`) always
   leaves the test too, and so does a `?` on an alias of such a name through
   single immutable `let` bindings, parenthesized or not (`let s = r; s?;`,
   #19988); a name bound twice, a mutable or `ref` binding, a `let else`, or an
   aliased name that a `const` / `static` item anywhere in the function shares
   (an inner item can be the binding the alias actually reads) is not read, so an alias
   reassigned or shadowed to a succeeding value, or questioned only on a
   branch, keeps its later pins. Helpers are read beside the test, in its
   body, and in an enclosing module imported by `use super::*` or `use
   super::name`, never from another file. A macro operand calling one refuses its own assertion.
   A call spelled with a path names the function that path resolves to, not a
   bare namesake of the caller's scope: a quiet `n::finish(0)` beside an
   exiting top-level `fn finish` keeps the credit of its later pins, and only
   the bare spelling (`finish(..)`) or the exiting function's own spelled
   path ends the run (#19988).
   The same hand-off through a callable argument refuses: a same-file wrapper whose
   fn-pointer (`fn(..) -> ..`) or generic `Fn`/`FnMut`/`FnOnce` parameter it calls
   whenever it runs (`fn run(p: fn() -> u32) -> u32 { p() }`), given an exiting helper
   in that position (`run(halt_u)`, a cast or qualified spelling included), ends the
   run before any later invocation; a wrapper that never calls that position, calls
   it on one branch only, or receives a quiet helper keeps the credit, and every
   same-named definition must agree on the position (#19988). A hand-off through a
   lazy iterator adaptor is read by whether the iterator is driven: an exiting
   helper inside the closure or fn item of a lazy adaptor (`map`, `filter`, and
   their chained kin, spelled `|x| finish(*x)` or `map(finish)`) ends the run only
   once the built iterator is consumed (a `collect`, `count`, `for_each`, `any`,
   or sibling terminal in the chain, a `for` loop over it, or a later drive of
   the bound name), while an adaptor whose result is discarded, bound to `_`,
   bound to a name that is never driven (a later `drop(name)` drops it without
   iterating), or held by a helper whose body only builds it keeps the following
   pins' credit. An eager `Option` / `Result` combinator is not lazy: `Some(..)`
   / `Ok(..)` run the closure or fn item of `map` and `and_then` at once and
   `None` / `Err` never do.
   `map`, `filter` and `inspect` are also eager methods of `Option`, `Result`,
   arrays and user types, so the lazy reading needs a receiver that visibly is
   an iterator: a chain of lazy adaptors over a range, over `iter`, `iter_mut`
   or `into_iter` on an array or `vec![..]`, or over `chars`, `bytes` or `lines`
   on a string literal, where the value is spelled in place or bound once by a
   `let`. A type of any other file may give those names an eager result
   (`library_value.iter()` returning an `Option`), so its calls are not read.
   Every other receiver (`opt().map(..)`, `v.first().map(..)`, a bare name)
   keeps the exit live, as does a combinator that calls its argument on
   `None` / `Err` (`or_else`,
   `unwrap_or_else`, `map_err`) and any adaptor whose consumption ripr cannot
   see (#19988). An asserted operand that discards the owner's value (`*
   0` or `& 0` in any integer spelling or `0.0`, `% 1`, `&& false`, `|| true`,
   on the call or a name bound to it) is no boundary observation. A
   subtraction whose two operands hold the same owner-derived value
   (`a - a`, `a.wrapping_sub(a)`, `a.saturating_sub(a)`, or two names
   bound to the same owner call, on the call or a name bound to it) discards it likewise: the
   difference is zero on both versions. Two names bound to different
   owner calls, or a name minus a literal, keep the observation, and a
   float spelling keeps it too (`NaN - NaN` is not zero) (#19988). A table cell
   reads like a plain literal: a cell both versions return alike (`[(0, 0)]`
   for `qty * 2` changed to `qty * 3`) credits nothing, and a test whose every
   owner call passes an unresolved cast (`over(-1i64 as u32)`) has no resolved
   activating input; a cast of an integer literal whose value the target type
   keeps (`10u8 as u32`) is resolved. The word `as` inside a string, byte
   string, raw string or character literal of an argument
   (`over("sold as is")`) is not a cast (#19606). A test body that holds any
   comment, and an argument that leaves a string open, keep the raw text: the
   argument split is not comment-aware, so a quote inside a comment could
   otherwise hide a real cast. A two-operand `&&`/`||` owner whose other
   operand is an unchanged comparison reads like one guarded by a Boolean
   parameter: the changed operand counts only on a pinned call where the other
   operand lets it decide. A row value counts
   as an expected value only when every row is constant: every row leaf is a
   literal, a negated literal, `None`, `Some`, `Ok` or `Err` (bare or
   called), a qualified path whose segments are all CamelCase other than
   `Self`, without generic arguments (`Kind::Empty`, `Status::Complete(5)`),
   or `vec![..]` whose tokens are literals and the punctuation
   `[ ] ( ) , - &`; parentheses, references, tuples and nested arrays of
   these are constant. A bare CamelCase name may be a `fn` or `const`, and a
   SCREAMING_CASE `const` may be computed by the owner (`const EXPECTED: u32
   = f(4);`), so neither is constant, nor is a call. An expected operand that names a value
   bound from rows that are not constant (a name in the loop's pattern, or
   one a `let` in its body binds) is treated as the owner's own output:
   `for want in [EXPECTED] { assert_eq!(f(4), want) }` runs its assertion
   but is not credited as a discriminator, as `assert_eq!(f(4), EXPECTED)`
   is not.
   RIPR-SPEC-0186 says when a loop-bound argument is a boundary input.
   `?` in a root test remains supported (an error fails an ordinary Result
   test); `?` in a closure is refused because its result could be discarded.
   The same holds for a `?` inside a trusted macro's operands in the test
   function's own body (`assert_eq!(parse(..)?, 91)`, #14116): its error
   fails the test, so it cannot skip the comparison. It still refuses when
   the macro call sits in a closure, an `async` block or a nested `fn`, when
   the operand holds a closure (`|`) or an `async` block, and in any
   function that is not a test (a helper's caller may discard the error).
   Exactly
   one compared operand is a complete call of the owner's name with nothing
   chained after it, and the other operand does not mention the owner's
   name (`assert_eq!(f(4), f(2) + f(2))` compares the owner with itself).
   Two row spellings read as that call (#19988): a name bound once by
   `let a = owner(q);` inside a constant-row loop and compared with the
   row's expected name (`assert_eq!(a, e)`), where the expected name's
   constant column is read rather than treating its pattern binding as
   opaque; and a tuple operand whose one element is that complete call
   and whose every other element is a literal, compared with a tuple of
   the same arity whose other elements are literals or with the row's
   expected name (`assert_eq!((0u32, owner(q)), e)`), which pins that
   element. A tuple whose owner element is folded or whose other
   elements are not literals, and an expected name bound from
   non-constant rows, keep the refusal. Every reading that holds the bare pin
   back (the same value on both versions, another branch's return, a
   contradicted literal) reads the tuple comparison as that one pair, so
   `assert_eq!((0u32, dbl(2)), (0u32, 4))` earns nothing that
   `assert_eq!(dbl(2), 4)` does not.
   A function of the test's own file whose body names the owner, directly or
   through another such function, computes its value from the owner: an
   expected operand that calls it, or names a `let` or constant whose
   initializer does, is the owner's own value and withholds the pin
   (`fn expected() -> i32 { f(4) }` with `assert_eq!(f(4), expected())`,
   #7714). Helpers are free, non-test `fn`s matched by name, so a same-named
   free `fn` withholds the pin; methods, sibling tests, helpers in other
   files and owner imports renamed with `as` are not followed. A helper that
   never reaches the owner keeps the pin.
   An `unsafe { .. }` block whose only content is that complete call (no
   statement, nothing chained after the call or the block; comments around
   the call are ignored) is the call:
   calling an `unsafe fn` needs the block, and the block's value is the
   call's value.
   A compared operand that is a plain identifier the test binds exactly
   once, by an immutable `let v [: T] = <call>;`, is that call (#6974) when
   `v` appears nowhere else in the test but as a whole operand of
   `assert_eq!` assertions (or one whole side of a plain lone-equality
   `assert!(v == e)`, see Lone-equality pins) on later lines, and the assertion is the
   statement right after the `let` and the only statement on its line (a
   statement between them, or one sharing the assertion's line, could
   change the value through a shared handle). A mention in such an
   assertion's message arguments (`assert_eq!(v, 4, "got {}", v)`) is not
   counted (#14158): it is formatted only after the comparison has failed,
   so it never decides the test; the binding must still be exactly one of
   the compared operands. A `mut` binding, a second binding, a
   borrow, a method call or argument use of `v`, a use before the `let`,
   or an initializer with anything around the call leaves the assertion
   unpinned. A primitive scalar result (cell-0094) is the exception: when
   the owner declares `bool`, `char`, `f32`, `f64` or a built-in integer
   type, and its own file neither declares nor imports an item of that
   name, the binding is `Copy` with no interior mutability, so no statement
   can change it. Its other uses may then also sit in another plain
   `assert!`, `assert_eq!` or `assert_ne!` after the `let`
   (`let b = bonus(4); assert!(b > MULTIPLIER); assert_eq!(b, 12);`), and
   statements may stand between the `let` and the pinned assertion. Every
   use outside the `let` must still lie in such an assertion, since an item
   (`const b`), pattern or other macro outside one can rebind the name. The
   pinned assertion names the binding once, opens its line, and sits in the
   `let`'s own block at its depth: leaving that block
   (`{ let b = f(); } assert_eq!(b, 12);`) or entering a deeper one
   (`{ use super::*; assert_eq!(b, 12); }`) may put another `b` in scope.
   Residuals: a generic parameter or a macro-generated item named like the
   primitive in the owner's file, and a non-std glob import bringing such a
   type into it. An expected operand naming a `let` whose initializer mentions
   the owner, directly or through further `let`s, compares the owner with
   itself and is refused, and so is one naming a value ripr cannot trace
   to a simple `let` (`let (same, _) = (f(4), 0);`). This binding scan runs
   only when the test names the owner outside the assertion under review;
   with no other mention, no binding can hold an owner call, so an
   unrelated `let (want, _) = (12, 0);` keeps the pin. Residual, shared with
   the bare call on main: an item `const` or `static` initialized from a
   `const fn` owner (`const W: u32 = crate::weight(4);`) is not followed.
   A local that only stands for a function is read as that function (#21498):
   with `let f = Meter::cost;`, each `f(..)` of the test reads as
   `Meter::cost(..)` and the binding as absent, for every rule of this spec.
   The `let` must be a plain, untyped, unattributed statement of the test's
   outermost block that binds a path without generic arguments and with a
   lowercase last segment. Nothing else in the test may bind that name or the
   path's first segment, no `use` may mention that segment, and the test may
   hold no other item and no glob import. Every later mention must be a call
   in code or in the arguments of a standard expression macro
   (`assert_eq!`, `matches!`, `vec!`, `format!` and the like). If any of this
   fails, the test keeps its own text. So does a test with a production function
   after it in the file, because that function's seam id and stub go by its
   byte place: any function outside the test code when the test is in a test
   module, and a function with a visibility when it is not (a private one below
   a test in a test file is a helper). Lines keep their numbers. ripr stores
   the source as it reads it, so a comparison with the file on disk reads the
   disk text the same way first.
   A sync free function returning a primitive scalar may also be pinned through
   `let f: fn(..) -> Scalar = owner_path; assert_eq!(f(args), literal)`
   (#9478), with either operand order. The shared local-alias reader requires
   one unattributed immutable ASCII identifier binding in the test's root
   statement list, a safe Rust `fn` type (no ABI,
   `unsafe`, type alias or cast), a plain function path, and only direct calls
   of the binding after its definition. A bare target is admitted only when
   the parsed test body binds no value of that name; the existing import,
   module, rival-owner and cfg gates still resolve its identity. No other
   declaration may bind the pointer's name (raw spellings count as the same
   name), and body-local glob imports refuse the alias. The original assertion
   must immediately follow that binding in the same root statement list,
   matched by both source text and line. Calls must
   close on one line and the existing 64-alias/body cap applies. The resolved
   call supplies reach and its own arguments, and the pin checks it under the
   existing owner and assertion gates. The original assertion's exact text,
   location and execution context are preserved. The changed tail must have
   the ordinary unconditional return-path gate, and the expected operand must
   be a literal. A blind comparison, a value computed from the pointer, any
   mutation, shadow, capture or forwarding of the pointer, and a deferred
   assertion supply no pointer pin. A `fn(..)` type is not a nested function
   declaration; actual nested `fn` items retain the existing refusal, except
   an inert one (#19467): a plain `fn name() ..` at the start of a statement,
   with a body and no parameters, qualifier, generics, raw name or attribute
   other than `#[cfg(..)]`, whose
   name occurs nowhere else in the test (never called, passed or shadowed),
   whose text does not mention the name being read, and whose body binds
   nothing and invokes no macro (no `let`, `const`, `static`, `for`, `match`,
   `use` or item keyword, no closure bar, no match arrow, no `!`). A test
   body with an `impl` or `trait` block, or with any non-ASCII character
   outside comments and literals, keeps the refusal for every nested
   `fn`, since such functions run without being named. A test with an inert
   nested `fn` reads as the same test without it. Async,
   associated, iterator and macro-generated owner credit is outside this rule.
   For a masked integer-cast tail, the selected pointer call must itself pass
   one unsigned literal that sets every nonzero mask bit the cast keeps. The
   mask, parameter and unique owner must be readable by the existing mask
   rules. The original parameter must reach the mask unchanged under the
   existing operand-rebinding refusal: an owner binding, assignment, closure
   or control-flow construct supplies no masked pointer pin. A call argument
   that sets every mask bit cannot certify a different operand produced by
   shadowing that parameter. Partial inputs are not combined across indirect calls, and an
   unread mask, zero kept bits or nonliteral input supplies no pointer pin.
   The ordinary direct-call mask guard retains its existing collective rule.
   A selected pointer call also supplies no pin when the existing integer fold
   proves its arguments give the same result before and after the change, and
   the existing bounded input grid finds another input that separates them.
   Thus `n.min(5)` changed to `n.min(6)` is not pinned by `f(3) == 3`, while
   `f(9) == 6` may pin it. Either equality order and a qualified binding have
   the same rule. The separating-input preparation is lazy and reused per pin;
   unknown folds and equivalent rewrites retain today's reading. This veto
   reads only the selected call's arguments and leaves ordinary direct-call
   infection and owner-identity rules unchanged.

2. Call identity, from the parser's item-container fact on the owner
   (`FunctionFact.item`: free, local, inherent, trait impl, or trait, with
   the `self`-receiver and body flags; the lexical fallback leaves it
   unknown):
   - A bare `name(..)` names only a module-level function without a `self`
     receiver. No other module-level function of that name may exist in the
     workspace, the test must not bind the name (`let`, nested `fn`, the
     test's parameters, a `for`, closure or match-arm pattern, or a macro
     such as `let_assert!` that mentions it), and the test's file must not
     rename an item to it (`use a::b as name`). As for a path (below), the
     owner must sit directly in a module ripr can place by parsing its
     file, and neither the owner nor any enclosing inline module may carry
     a `cfg` or `cfg_attr` attribute, outer or inner (#7082): a
     complementary cfg may compile a same-named `static`, `const` or `use`
     that the bare name reaches instead. Nor may the owner's file be
     droppable by a cfg: a `cfg`, or a `cfg_attr` whose attributes name
     `cfg`, `cfg_attr` or `path`, as an inner attribute at the top of the
     owner's file or of any file on the chain that compiles it into its
     crate, or on the out-of-line `mod name;` declaration of each step of
     that chain, lets a same-named module replace the whole file. A
     `cfg_attr` that only toggles lints or docs
     (`#![cfg_attr(docsrs, feature(doc_cfg))]`) does not. An include edge,
     an unresolved chain, or a non-root file with no recorded chain (ripr records none for a `#[path]` it cannot resolve,
     such as one under `cfg_attr`) fails closed
     (`a_cfg_gated_owner_is_not_reached_by_a_bare_call`,
     `an_ancestor_file_a_cfg_may_drop_gates_the_owner`,
     `a_cfg_attr_path_on_the_owners_declaration_gates_it_through_real_composition`).
     The same file rule applies to a path call. The test's binding of the
     name must resolve to the owner (#7097): a `static` (plain or `mut`),
     `const`, tuple or unit struct, or extern item of the name in the test's
     body or own module scope takes the call, so it refuses; an explicit `use` binding the
     name must be the only one in its scope and resolve to a module
     holding the owner — the owner's own path (`self`/`super` from the
     scope, `crate` under the owner's root, or the owner's library crate
     name from the manifest authority) or one `use` re-exporting it; a
     glob must deliver the owner's binding from such a module holding no
     twin (an item, a `use` to elsewhere, or a macro that may emit one);
     and with neither `use` nor glob the test must sit in the owner's own
     module. Type-only items (`mod`,
     `trait`, `type`, `enum`, `union`, braced `struct`) share no
     namespace with the call and keep the pin. A `super` at the top of an
     out-of-line file climbs into the inline scope holding its `mod`
     declaration in the declaring parent, so `use super::name` and
     `use super::*` there resolve past it; include edges never climb.
     Anything unplaced — a
     foreign crate, an unresolved path, a re-export chain past one hop (the
     followed names below read a longer one) — refuses
     (`a_bare_call_to_an_imported_same_named_twin_is_not_a_pin`,
     `a_bare_call_beside_a_competing_import_is_not_a_pin`,
     `a_same_named_item_in_the_test_file_is_not_the_owner`,
     `a_bare_call_through_the_owners_own_import_pins_beside_a_twin`,
     `a_bare_call_through_a_glob_pins_only_past_the_owners_module`,
     `a_bare_call_without_an_import_pins_only_in_the_owners_module`,
     `a_same_named_type_only_item_in_the_test_file_keeps_the_pin`,
     `a_unit_struct_twin_refuses_the_bare_call`,
     `an_extern_twin_refuses_the_bare_call`,
     `a_static_mut_twin_refuses_the_bare_call`,
     `an_out_of_line_super_glob_pins_past_the_declaring_parent`,
     `an_out_of_line_super_use_pins_past_the_declaring_parent`,
     `an_out_of_line_super_glob_refuses_past_a_parent_twin`).
     A same-package integration test can call a public function at the
     library root through `use ::fx::scale;` even beside a local `mod fx`
     or an import of that module (#22022). In Rust 2018 and later, the
     leading `::` selects the extern prelude. This reading needs a single
     unconditional import in the test's module or outer block, a known
     library name and edition, and no closer binding of `scale`. A root
     `extern crate` alias can redirect the name. An uncertain root, an
     edition override or a diff that might redirect the import leaves
     the ordinary checks in force. In Rust 2015 the path starts at the
     crate root. Changing the edition can therefore change the binding
     of an unchanged import, even by adding `edition.workspace = true`.
     The additional reading accepts unchanged manifests and simple
     one-line version bumps.
     For this additional diff reading, a direct `assert_eq!` comparison
     must pin an integer literal that exactly one version returns at that
     call. Both versions must evaluate there. A body import, a discarded
     path, a dead assertion or a call in another function cannot supply
     the input. A test that checks only `scale(0)` misses the change from
     `n * 2` to `n * 3`. A live check of `scale(2)` can distinguish them
     (`absolute_imports_beside_a_local_module`,
     `an_absolute_import_needs_a_live_library_binding`,
     `an_absolute_import_is_not_a_second_call`,
     `an_absolute_import_needs_a_distinguishing_assertion`,
     `owner_pin_absolute_import`, `owner_pin_absolute_import_equal`).
     The library's name at the head of a `use` may be bound to
     something the scope table does not show (#21514). The reading
     withholds only on what this workspace's source spells, and leaves
     everything it cannot follow as it was read before. When the scope
     declares a module of that name, or the scope or the test body
     imports one by a path this workspace resolves (`use common::fx;`
     beside `mod common { pub mod fx .. }`, through `self`, `super` and
     `crate`, across files, also a helper file that several targets
     mount, and through further imports and globs for a bounded number
     of steps), the `use` refuses when that module hands out another
     item of the owner's name: a constant, static, tuple struct or unit
     struct declared there, or a re-export or glob that leads to one in
     this workspace (an explicit re-export, a function of the name, or
     anything that binds the name under a `cfg` or `cfg_attr` shadows a
     glob beside it; a function
     counts only under another name). For a longer path
     (`use fx::math::scale;`) the module it ends in is the one asked,
     and a path this reading cannot follow keeps the library. A module that holds no such item
     keeps the library, so a module that forwards the real function
     keeps its pin. Only what the importing module can see counts, by
     the item's visibility (`pub(crate)`, `pub(super)`, `pub(in ..)`,
     private from the module itself and its descendants). A module,
     import or item under `cfg` or `cfg_attr` is not read, except
     `cfg(all())` and, inside one crate, `cfg(test)`. A body import
     counts only when written in the body's own block, and any `use`
     or `extern crate` there that binds the name, read or not and under
     whatever attribute, shadows the module scope's binding unless it
     is shown to lead to such an item (also a function of the name,
     which leaves the module's binding in force for the compiler: a
     look-alike beside it stays credited). A module that a glob brings to
     the scope (`use super::*;`) is read like an imported one, unless
     the scope writes `extern crate` of the library or an import of the
     name under a `cfg`. An import of a
     function, constant or macro of the name keeps the library, a plain
     path through another crate stays unread, and so do a module whose
     file the index does not hold and a `crate::` path in a file that
     several targets mount.
     The `use` also refuses when the name is bound to another crate's
     item through `self` (`use helper::fx::{self};`) or under a raw
     alias, to another crate (`use helper as r#fx;`), or by
     `extern crate other as fx;` among the top-level items of the file
     or the target root, under no `cfg` (`extern crate self as fx;` is
     the library). A first
     line the compiler reads as an inner `cfg` or `cfg_attr` and the
     parser as a shebang (`#!/**/[cfg(any())]`), in the test's file or a
     file that mounts it, refuses the tests, whatever the predicate; a
     doc comment keeps the line a shebang. `r#cfg` and `r#cfg_attr` are
     read as `cfg` and `cfg_attr`, and are never taken as always on
     (`a_library_name_bound_to_something_else_is_not_the_library`,
     `a_first_line_the_compiler_reads_as_an_attribute_is_not_a_shebang`,
     `a_cfg_under_its_raw_spelling_is_a_cfg`).
     A bare call that a module glob delivers (`use fx::*;`) also refuses
     when an item-position macro call in that module writes another
     value of the owner's name where the scope table does not show it
     (#21514): an `include!` (also `std::` and `core::`) of one plain
     string literal whose file, read inside the repository, parses and
     declares at its top level a static, constant, function, tuple
     struct or unit struct of the name, or a call of a `macro_rules!`
     that has one definition in the calling file and the files below
     it, when it has one arm whose expansion parses as plain items and
     declares such an item, and when that definition is shown to be in
     textual scope at the call: among the calling file's own items
     before the call, or among the items of a file that a top-level
     `#[macro_use] mod` under no `cfg` in the calling file mounts
     before the call. A definition that a file above brings into scope
     does not withhold, since another target may compile the calling
     file without it. A definition spelled in a pasted file or inside
     another macro counts as a further definition of the name. A written
     item whose own text spells the name again outside comments and
     strings (`fn scale(n: u32) -> u32 { fx::scale(n) }`,
     `{ use fx::*; scale(n) }`) may hand the call on and does not
     withhold. A test
     whose body also names the owner as the last segment of a path
     (`fx::scale(2)`, `use fx::scale as real;`) keeps its reading.
     Pastes and such macro calls inside the pasted file or expansion
     are followed for a bounded number of steps; a paste an expansion
     writes starts from the caller's file. Nothing else withholds: a
     computed path, an unreadable file, an expansion with
     metavariables, a macro with several arms or several definitions, a
     definition under `cfg`, in a file with an inner `cfg` or outside a
     module's own items, a macro name that the calling file imports,
     aliases or may take from `#[macro_use] extern crate`, a module,
     import or crate alias named like the call's first segment, a macro of another crate, an
     imported item (`use`) in the pasted text, and every call,
     definition or declaration under `cfg` or `cfg_attr` read as before
     (`an_item_written_beside_a_glob_takes_the_name`).
   - A path call `a::b::name(..)` (#6974) names the same free function only
     when the path resolves to exactly the module that declares the owner.
     There an explicit `fn name` takes the value name from every glob, and
     any other item of the name (a `use .. as name`, a re-exported variant,
     a tuple struct, a macro-emitted item) fails to compile, so imports and
     types elsewhere cannot capture the path. Every segment is a plain
     identifier not starting with an upper-case letter (no leading `::`, no
     generic arguments, no `r#`), and the path is one of:
     - `self::` or `super::`, followed by any run of `super` and then module
       names, from a test in the owner's own file, resolved from the
       test's inline modules without climbing out of the file;
     - `crate::` and module names, from a test that composes under the
       owner's crate root, when the owner's file is that root;
     - an import name of the owner's library from the test's crate manifest
       (`krate::name(..)` in an integration test), and module names, when
       the owner's file is the library root. No workspace file may rename
       another item to that name or spell it `r#name`, and the test's crate
       may not bind it itself (a `mod`, `struct`, `enum`, `union`, `trait`
       or `type` of the name, a `use` of the name, or any glob, in a file of
       the test's crate).
       A file that composes only under another explicitly declared Cargo
       target (a manifest `[[bin]]`, `[[example]]`, `[[test]]` or `[[bench]]`
       `path` other than the test's own root) is not a file of the test's
       crate (#11123); a file whose placement is unestablished still is
       (fixtures `declared_target_glob_public_call` and
       `undeclared_target_glob_public_call`).
     The owner must sit directly in a module (not a fn body or an `impl`)
     that ripr can place by parsing its file. Neither the owner nor any
     enclosing inline module may carry a `cfg` or `cfg_attr` attribute,
     outer or inner (`#![cfg(..)]` in the fn body or module): a
     complementary cfg may compile a same-named `static`, `const`, `use` or
     module in its place, so the path no longer has to reach the owner. Any `r#name` of the owner's
     name in the workspace (a raw twin the uniqueness gate's name match
     misses) and any macro invocation in the owner's crate whose input names
     the owner (`twin!(name)` may emit a `fn name`
     under a cfg that drops the owner; the assertion macros listed as
     non-returning are exempt) refuse the path. A path to any other module,
     including one that re-exports the owner, does not pin under this rule.
   - Followed names (#21350). When the rules above give no answer, a second
     reading follows what the files write:
     - a re-export that starts at a child module of its own module without
       `self::` (`mod rates; pub use rates::scale;`). A path that starts
       with `::` is not read this way, since from the 2018 edition on it
       names a dependency;
     - a glob re-export (`pub use rates::*;`) that names the owner's own
       module, when it is the only glob import of its module, no import
       there binds the name, and the module holds no macro call, `include!`
       or macro definition and no item with an attribute or derive that may
       be a macro. A written item takes a name from a glob, and a
       second glob may supply the name when the first cannot hand over a
       private owner;
     - a path call that walks module by module to a module that hands over
       the owner, for an owner outside the crate root file:
       `krate::rates::scale(2)`, `crate::rates::scale(2)`, `krate::scale(2)`
       through a root re-export, and `rates::scale(2)` after one plain
       `use krate::rates;` in the test's own module. For the last form the
       test body may spell the module's name only as the start of a path
       and may hold no glob import, the import carries no alias and no
       `cfg`, and the test's crate may not bind the crate's name.
     - a chain of at most four re-exports, by name or by glob (#22700).
       Each module on the way must meet the rules for one re-export: it holds
       no twin of the name, and its one import of the name, or its only glob,
       leads on to the owner. An import that comes back to a module already
       passed uses up the steps and gives no answer.
     - a path that starts at another library of the workspace (#22716):
       `use facade::scale;` or `facade::scale(2)`, where `facade` holds
       `pub use rates::scale;`. The manifest of the test's package must give
       that name to one library only, and neither the test's crate nor the
       root of `facade` may bind the name. The re-exports in `facade` count as
       steps of the chain above. A crate renamed on the way
       (`pub use rates as core;`) is not followed.
     Every out-of-line `mod name;` on the way must be declared in the module
     the path has reached, not in a function body and not at another depth
     of the same file. In the 2015 edition, or in a package that sets an
     edition for one target, a re-export below the crate
     root that starts with a bare name is not followed, since it starts at
     the root there. An import in an inner block of the test body gives no
     answer. The reading is not taken at all for a doc example, or
     when any module of the test's file holds a macro call or an `include!`
     among its items (it may write an import or a module that takes the
     name), when any file of the test's crate renames something to the
     crate's name, declares or imports that name, or holds a glob import
     that does not start at it (`extern crate helper as fx;` in the test
     target's root file reaches every module of the target), when the
     owner's crate root declares or renames that name, or
     when the test's file, the owner's file or a file above either starts
     with `#!` other than `#![`. A build may drop what a `cfg` guards, and
     then a glob or a macro beside it may supply the name, so this reading
     also follows no re-export that carries `cfg` or `cfg_attr`, enters no
     module that carries one, that a file under one mounts or that shares
     its name with another inline module, and is not taken when an import
     in the test's file or anything in the test body names `cfg`, when the
     test's file, the owner's file or a file above the owner spells
     `r#cfg`, or when a `mod` on the way to the owner has a `path`
     attribute written in any way but `#[path = ".."]` or
     `#[path = r".."]`. A path call is not read when the test body holds a
     `use`, a `mod` or an `extern`, and `use twin::rates::{self};` counts as
     an import of `rates`. An attribute macro or a custom derive may write
     an item or replace the one it sits on, so the reading is not taken when
     any item of the test's file carries one, or when one sits on a `use` or
     `mod` of a module the path enters. These are not counted: the
     common compiler built-ins listed in `free_module_path.rs` and
     `inert_attribute.rs` (`cfg_attr` is not one); `#[test]`; a known test harness
     attribute written by its full path or imported by it; `#[case]` beside
     `#[rstest]`; and a derive of bare standard names. `test`, the harness
     names and the derive names are counted after all when the file, its
     crate root, the owner's file or the owner's crate root imports the name
     from elsewhere or holds a `#[macro_use] extern crate`, or when any file
     binds the harness crate's name to something else. A dependency that
     `Cargo.toml` renames to a harness crate's name is not detected. Every
     other attribute or derive is counted, `#[derive(Serialize)]`
     included. A test the rules above already credit keeps its
     credit whatever this reading says.
     The reading finds the function in the new files, and a test tells the
     two versions apart only when it called the same function in the old
     ones. So for a diff, the old text of each edited file on the way is
     read too: the modules the names were looked up in, the owner's module
     and every module around them must have been there, and the imports,
     modules and other items in them that give the owner's name or a
     module's name on the way must be the same, attributes
     included, comments, layout and visibility apart. Every glob import,
     `extern crate` and `extern` block there counts, and beside a glob also
     every item-level macro call and every attribute or derive that may be
     a macro. The modules of an integration test and the `#[cfg(test)]`
     modules of a unit test are read as the new files have them, since the
     new test is what runs against either version. A `#[test]` in a module
     that product code shares counts that module as on the way. A file on
     the way that the diff moved there gives no answer, unless it moved
     between `rates.rs` and `rates/mod.rs` and spells no `path`. When part of the diff was
     not read (`--path`, `--exclude` or a `linguist-generated` mark left an
     edited file out, for example), or when it sets or drops a `path`, `package`, `name` or
     `edition` key, removes a table header or edits a `[lib]` header in an
     existing `Cargo.toml`, the reading is not taken; a dependency added on
     one line (`h = { path = "h" }`) is no such edit, unless it has a
     `package` key or the name of a crate or module on the way. A deleted file does
     not count as an unread part, since a file on the way still exists, and
     neither does a binary file with an extension other than `.rs` or
     `.toml`. An import written without a space after `use`
     (`use{tw::scale};`) in the test's file or in a file on the way is not
     read by the rules above, so there the reading is not taken either.
     Pinned by `crates/ripr/tests/free_module_path_reach.rs`.
   - A method call `recv.name(..)` names only a function with a `self`
     receiver in an `impl` or `trait` block. `recv` must be a plain local
     binding, and every `let` that binds it must be a simple
     `let [mut] recv [: T] = ..;` whose type ripr can read: an annotation,
     a struct or tuple literal (`T { .. }`, `T(..)`), or a constructor call
     whose signature returns the type. When no inherent member takes
     precedence, the standard `default` and `from` trait constructors return
     the type directly and `try_from` requires `?`, `.unwrap()` or `.expect(..)`.
     A same-name inherent declaration whose impl type could alias the
     receiver prevents this fallback. A separately established nominal
     type's inherent constructor does not compete.
     An inherent constructor is admitted only when it is the type's one
     associated function of that name and declares `-> Self` (or
     `-> T`), or `Result`/`Option` of it followed by `?`, `.unwrap()` or
     `.expect(..)`. A qualified constructor return counts only when its path
     resolves to the impl type's declaring module (#17150). Other admitted
     binding forms include a unit struct's own name (`let recv = Unit;`) and a
     byte-slice expression (`&[..][..]`, `&b".."[..]`). A receiver that no
     `let` binds is a path expression: `Unit.advance()` is typed as
     `let recv = Unit;` would be (#7083). Telling what a bare name resolves to
     takes name resolution, so a bare name types its receiver only in a shape
     where nothing else can supply the name. The workspace must declare it
     exactly once, as a non-generic unit struct (`struct Unit;`), and in the
     test's own file. Every other spelling of the name in the workspace must
     be an `impl` header, a method call (`Unit.f(..)`), a `let`
     initializer (`= Unit;`) or a path that the parser reads as a type or
     an expression (`u: &Unit`, `run(Unit)`, #21430). No workspace `macro_rules!` matcher may take an
     `ident` or `tt` fragment, no file that defines a macro may spell the
     name (one `struct Unit;` in a macro body declares a type per
     invocation), every workspace glob import must be a `crate`,
     `self` or `super` path through declared workspace modules that no
     workspace `use` or `extern crate` also binds (so neither a foreign glob
     nor `use std::u32 as nums;` with `use crate::nums::*` qualifies, even
     beside an unrelated `mod nums`), no workspace file may use
     `include!` or `#[path]` (either spelling, including raw `#[r#path]`),
     and the name may not be a prelude value
     (`None`, `Some`, `Ok`, `Err`). Review found that imports
     (`use self::Kind::Unit`, a lower-case `pub use std::u32::MAX`
     re-export), raw identifiers, macro input, `include!`, Unicode
     whitespace inside a macro matcher and a prelude name can each put
     another value under the name, so any of them refuses. Items a derive
     or attribute proc macro emits stay invisible, as for every other rule.
     An item-position macro whose definition is not in the
     indexed workspace text may emit unread items, so any such invocation
     in the workspace refuses (#7160).
     An inline receiver `T::f(..).name(..)` is typed exactly as
     `let recv = T::f(..);` would be, so `Stack::new(1).depth()` pins
     `Stack::depth` under the same constructor-signature rules. One
     `.unwrap()` or `.expect(..)` may follow the constructor (#20447):
     `Version::parse("1.0.0").unwrap().is_prerelease()` is typed as
     `let v = Version::parse("1.0.0").unwrap();` is, unless the receiver
     itself spells the method's name.
     White space may stand before each `.` of an inline receiver, as rustfmt
     writes a long chain; a comment there may not.
     `krate::Version::parse(..)`, inline or in a `let`, names the type through
     its library when `krate` is the library's name, its root shows the
     workspace's one declaration of the type to everyone, and nothing ripr can
     read may give `krate` to something nearer. An expression, unlike an
     import, finds an item or glob of its own module before the crates it
     links. So these refuse: in the test's body, an import of `krate`, a glob,
     a module or a macro call that spells `use`; in the test's module, an item,
     import or macro call that may supply `krate`, or a glob import of a module
     that may, followed for at most three steps; in either, an attribute or a
     derive that is not known to be the compiler's or the standard library's,
     since a macro can write an item beside the one it marks. An
     `extern crate .. as krate` in any file ripr indexes refuses too, with or
     without a `cfg` and also in a macro, because at a crate's root it names
     the crate for every module; `extern crate self as krate` in the library's own root does not.
     The file that roots the test's crate must be one ripr indexed and Cargo
     builds, and the library's manifest must not make it only a `cdylib` or
     `staticlib`, which Cargo links to no test. A module of the library that
     passes the type on by a glob must hold no item macro call and no such
     attribute or derive. A `mod util;` that several test files mount is
     read from its default path; one with a `#[path]` is not. `::krate::Version::parse(..)`,
     documentation tests and a nested module of edition 2015 keep the earlier
     reading. `assert!(T::f(..).unwrap().name())` on a bool owner is read
     under Bool-owner pins below.
     A bare call of a function that declares the type it returns types its
     receiver too (#20447): `fn version(text: &str) -> Version { .. }` makes
     `version("1.0.0").is_prerelease()` and `let v = version("1.0.0");
     v.is_prerelease()` read as `let v: Version = version("1.0.0");` does.
     Only the type is read; the value the function builds stays unknown. The
     bare name must reach one indexed function: a function of the test's file
     by the same-file helper identity; the workspace's only free function of
     that name by the bare-call rules of this spec; or a visible top-level
     function of a sibling file module of the integration-test crate
     (`mod util;`) that the test file's lone glob (`use util::*;`) or its one
     import of the name (`use util::version;`) binds, with no binding of the
     name in the test's body. The function is free, has a body, is not
     `async`, and carries only attributes the compiler resolves to nothing
     (`track_caller`, `inline`, `allow`, ..) or a `cfg` that its tests always
     satisfy, as below; the test is no documentation test. Its declared return type is one
     plain name, not one of its type parameters, that leads from the
     function's own module to the workspace's one declaration of a type of
     that name, which no `cfg` may drop. A module reaches the declaration by
     holding it; by its one import of the name, unaliased and without a
     `cfg`, of a module that reaches it; or, with no import of the name, by a
     glob import without a `cfg` of a module that reaches it, when the glob
     can see it (a `pub` item, a `pub(crate)` item within the crate, or any
     item through `use super::*`). At most three such steps are followed
     (`use super::*;` over `pub use version::Version;` is two). A module
     declared twice, or behind a `cfg` the function does not share, is not
     followed, and a glob gives way to an item of its module that takes the
     name, to an `include!`, and to a macro call when the call or a workspace
     macro spells the name. Each module on an import path is one that its
     parent declares or imports once, under that name and without a `cfg`; a
     module that only a glob or a macro supplies, an alias, and in edition
     2015 a bare path outside the crate root are not followed. The called
     name is followed to its function in the same way, from the test's module
     or its own top-level import; in the test's own crate `#[cfg(test)]` drops
     nothing. So a helper in a file that only tests compile
     (`#[cfg(test)] mod test_util;`) types its receiver in the tests of
     another file of that crate that import it by name at a module's top
     level, or by a glob that is that module's only one. Each `cfg` on the function, its file, the files
     above it and the `mod` items that mount them must hold in a test build
     whatever the features and the target are (Miri aside): `cfg(test)` and
     `cfg(any(test, feature = "x"))` do, `cfg(all(test, feature = "x"))`
     does not. An integration test, a binary or another package links the
     library without those files, so there they stay refused. For such a
     helper, and for any in a test module that imports the name or holds a
     glob, a macro ripr cannot read may write a second item of the name: a
     derive other than the standard ones or an attribute that may be a macro
     in the test's body refuses, and beside a glob so do those two on an item
     other than a function and a macro call that no indexed `macro_rules!`
     defines. An attribute
     that may be a macro on an import or a module, and an inner attribute in
     the function's body, refuse. A name no declaration or import is seen to
     bind types nothing: `String` of the prelude and `Duration` of `use std::time::*`
     are not a workspace `String` or `Duration`. A `Result` or
     `Option` return, a reference, a qualified or generic return type, and a
     helper called by path (`util::version(..)`) keep the earlier reading.
     A name bound by any other pattern (a closure parameter, a `for` or
     match-arm pattern, a destructuring `let`, a nested `fn`, the test's
     parameters, a macro that mentions it) leaves the type unestablished. A
     named type must be a struct, enum or union declared in the workspace,
     and a multi-segment annotation (`let q: T`, `q: &T`, a test parameter)
     is read by its last segment unless its qualifier is shown foreign
     (#19560). With FIRST the first path segment (after every `&` layer with
     its optional lifetime and `mut`, and an optional leading `::`; a raw
     `r#` spelling of FIRST, a `mod` name or a binding denotes the same
     name), the qualifier is shown foreign when FIRST
     is `std`, `core` or `alloc` and the file neither binds nor declares
     that name; when the test's file binds FIRST by a `use`
     or `extern crate` whose path root (through `as` aliases and brace groups)
     is itself shown foreign, and no `mod FIRST` declares it; or when nothing
     in the file binds FIRST, it is not `crate`, `self`, `super`, `Self`, a
     workspace crate name (package or `[lib]` name, hyphens folded to
     underscores) or the root library name, and the file has no glob import
     that could bring a module of that name into scope, so only the extern
     prelude can supply it. A module or alias bound to the workspace
     (`use mycrate::models;`, `use mycrate as mc;`), a `mod` declared in the
     file, a possible glob, `crate`/`self`/`super` and a workspace crate name
     are not shown foreign and keep the last-segment reading, so
     `let q: std::path::Path` is not a call on a workspace `Path` that shares
     its last segment while `let q: models::Path` after
     `use mycrate::models;` is; a single-segment annotation is unchanged.
     Two limits follow from reading only the file's own items: a glob does
     not rebind `std`, `core` or `alloc`, so a workspace module of such a
     name reached only through `use mycrate::*;` is read as the sysroot
     crate; and a crate bound to itself (`extern crate alloc;`,
     `use std::{self};`) is not shown foreign and keeps the last-segment
     reading.
     A name that only another crate can supply is not the workspace type
     either (#21579): the test's module declares no item of the name, imports
     it nowhere, calls no macro at item level, and its globs all name crates
     whose library is not indexed (`use dep::prelude::*;`). A glob of `crate`,
     `self`, `super` or a module written in the file, an indexed workspace
     library, or an import inside the test's body keeps the reading; one plain
     `use super::*;` in an inline module is followed to the module around it.
     A module of that name in the test's module refuses, and so does
     `T::new(..)` in an integration test when the inherent `new` is not `pub`:
     the call can only be a trait's. A file under `tests/` that one target
     compiles together with the type's file (through `#[path]`) is no such
     test. Known limit: a facade outside the workspace that re-exports the
     workspace type is not indexed, so a glob of it withholds the credit.
     The test's file must not import it from outside the workspace,
     rename another item to it, or declare a `type` alias of it. The names
     under which the test's package imports the library of the changed
     method, read from the manifests, are inside the workspace (#23399):
     `use gauge::Cap;` in a member's `tests/`, or `use meter::Cap;` for a
     renamed dependency. Another crate under such a name is outside. A rename
     refuses in either spelling: `r#Window` denotes `Window`, so a
     raw-identifier alias rebinds the same name (#7067). Related-test
     reach shares the single-file rename refusal: a rebound receiver keeps
     a name-only relation, never `direct_owner_call`. A type
     declaration of the name in the test's own module scope shadows the
     production type for that test (#6905), so it refuses the pin rather
     than crediting the production method. A macro definition or invocation
     in that scope whose text declares the name may emit the type, so it
     shadows the same way (#6948 review). The owner's own enclosing module
     is not a shadow (#6957): when the production declaration sits in an
     enclosing non-root module, a binding of that name still names the
     production type. A same-file test-module declaration alongside it, and
     any test-file declaration for a cross-file owner, still refuses. A
     declaration of the name at an out-of-line parent module's root
     shadows the same way (#6950): the test file's composed parent chain
     is its enclosing scope beyond its own file, except the parent root
     holding a root-level owner, which is the production scope. The parent
     root the owner's own `impl` takes its self type from is the
     production scope too (#21297): the owner's file declares no item of the
     name and binds it by one plain top-level `use` of `crate::T`,
     `super::T` or a longer `super` path, or by a glob of that root with no
     macro called at the file's top level, and that root declares `T` once,
     as a written `struct`, `enum` or `union`. A
     qualified call `Type::name(..)` whose type the test's own file
     declares runs that type, so it keeps a name-only relation rather than
     `direct_owner_call` (#19619), in one closed form only. The test fn is a
     module-level `#[test] fn name() { .. }` (its only attribute exactly
     `#[test]`, doc comments aside; not `async`, `unsafe`, `const` or
     `extern`; no parameter, generics or return type) whose body, masked for
     comments and strings, is nothing but assertion macros (`assert!`,
     `assert_eq!`, `assert_ne!`, `debug_assert*`) over calls
     `Type::name(..)`, literals, operators, parentheses and `!` (no `let`,
     `use`, nested item, block, other macro or format capture). The type name
     at that module is a `struct`, `enum` or `union` the file declares, by a
     declaration in the module, an explicit `use`, or a glob of an inline
     module of the file for a plain `pub` item (a `pub(crate)`, `pub(self)`,
     `pub(super)` or `pub(in ..)` item is not read; a glob of an ancestor
     module reads any item); the file holds exactly one
     inherent `impl <Type>` method of the owner's name for it, and that
     method is closed: no generics, `self` receiver, `where`, attribute other
     than a doc comment, `async`, `unsafe` or `extern`; every parameter type
     and the return type a plainly spelled primitive (`bool`, `char`,
     `u8`..`u128`, `i8`..`i128`, `usize`, `isize`, `f32`, `f64`) with the file
     declaring and importing no item of such a name; and every identifier of
     its body a parameter name or one of `if else match true false return`
     (a parameter directly before `{` is not read). The file spells no name
     or `use` path segment like an assertion macro, imports no name `test`
     or like an inert attribute (`derive`, `allow`, `doc`, ..), holds no
     inner attribute below the file root and no non-inert one at the root,
     and holds no `macro_use` or `extern crate`. A path through `crate::` is not
     read, because the same file text can be compiled under another root
     (`mod x;`, `#[path]` from `src/`, `include!`), and the package must read
     paths as edition 2018 or later. The rival `impl` sits directly in
     modules (not a fn body or `const` block) with only inert attributes. No indexed file may mount the test
     file again or change its meaning (no `#[path]`, word `include`,
     `macro_use`, assertion-named `macro_rules!`, macro-built `mod $n;` or
     `#[$a]` in the workspace, no out-of-line `mod` named like the file,
     case ignored, and no indexed file in an edition 2015 package), because the
     mounting file brings its own macros, crate and edition. A file the index skips is not read (a known limit). The rival method is plainly `pub`, because method
     resolution skips a method the test cannot see for a trait method.
     Any other shape keeps its earlier reading: a body with an operator on a
     crate type, a `Drop`, a `Deref`, a const or static read, a call, a `let`
     or a cast; a test that also reaches the crate by a helper, a fn item
     used as a value or another crate fn; a `type` alias; a longer path, a
     method call, an out-of-line module, a `use ... as` rename, a cfg or
     other rewriting attribute on a binding item, a macro definition or
     item-position macro, a `#[path]`, a second candidate method, and more
     than 32 declarations or `impl` blocks of the name. The form leaves the
     test no wrapper (nested fn, closure, attribute) around its assertions,
     because a name-only relation beside an inert assertion can rank above the
     direct call it replaces; shapes outside the form read as before. A
     root-level `use ... as <name>` rebinds the name to a different type
     and shadows too; a plain root-level `use` may re-export production,
     so only renames refuse. An unresolved chain, an `include!` edge, or
     a missing or unparseable parent refuses rather than guessing.
   - The receiver type must dispatch to the owner: the inherent `impl`'s
     self type, the trait impl's self type, or, for a trait default method,
     a type with an `impl .. Trait for <type>` in the workspace. A trait
     method also needs its trait in scope: the test's file imports it by
     name from a workspace path (`crate`, `self`, `super`, a workspace
     package, or its `::`-rooted form), declares it, or globs the owner
     crate's root (`use krate::*;`) while that trait is declared plain `pub`
     at the top level of the root file and nowhere else in the workspace
     (#17762); a private or `pub(crate)` root trait is not delivered. A
     byte-slice
     receiver never credits a name `&[u8]` itself resolves (slice methods,
     prelude and `std::io` trait methods). A named receiver never credits
     a by-value prelude trait method name (`count`, `map`, `into`,
     `into_future`, `Iterator`'s `eq`/`ne`/`cmp`/`partial_cmp`/`lt`/...):
     method lookup tries `T` before `&T`, so `Iterator::count(self)` takes
     `c.count()` before an inherent `count(&self)` whenever the type is an
     iterator, and ripr cannot see which std traits a type implements.
   - No other workspace definition of the name with a `self` receiver and a
     body may exist (an override, another type's inherent method, another
     trait's method), except a pure `(**self).name(..)` / `(*self).name(..)`
     forward. A definition the parser did not index (a `macro_rules!` body)
     counts when its `fn name` text is visible. A definition in a
     lexical-fallback file always counts. For a method call, a definition
     in an `impl` of a different declared named type does not count
     (#15276): `impl Shape for Line` cannot take a call on a receiver typed
     as the owner's `impl Shape for Square`. Both self types must be plain
     non-generic names of a declared `struct`/`enum`/`union` that no
     workspace `type` alias, `as` rename, or same-file `impl<..>` generic
     parameter also binds; same-named types in different modules still
     compete, as do trait default bodies.
   - An associated call `T::name(..)` (#6617) names only an associated
     function (no `self`) of an inherent `impl T` block, for a
     `return_value` (or bool-tail `predicate`) probe; a whole-value field
     pin through `T::new()` is not read. `T` is the owner's self type: one
     CamelCase identifier other than `Self`, without generics, that exactly
     one workspace `struct`, `enum` or `union` declares, and that no indexed
     file gives to a `mod`, `trait` or `type` alias (a module `T` would make
     the call a free-function path, which is the module-path shape and never
     this one; a module path never has a CamelCase segment). No other
     workspace definition of the name may be path-callable: an inherent or
     trait-impl function of any type, a trait item, an unknown container
     and every unindexed `fn name` compete; a module-level or local free
     function cannot be the target of a type path and does not compete
     (RIPR-SPEC-0172). On the test side the call is exactly
     `T::name(..)` with nothing chained after it, in the test's own body
     (no borrowed helper), and the test sits at its file's top level. The
     file must import `T` at file level as `use <krate>::T;` where
     `<krate>` names the owner's library from the test's crate (the
     manifest authority, or a workspace package name in a synthetic index
     without one) and the test's crate does not bind `<krate>` itself.
     Every `use` in the file that names `T` must be such an import: an
     alias (`as`), a glob, a brace list, another root, a longer path
     (`use <krate>::m::T;`, which may pass through another crate's
     `pub use`) or a nested module's import refuses, as does a declaration or `type` alias of `T` in the
     test's file, a rename to `T`, a `use` or item of `T` in the test body,
     or a macro in the body that mentions `T`. The owner's library must not
     export another `T` (a foreign `pub use` or glob). A `cfg` on the
     owner, its `impl`, an enclosing module or its file refuses, as for a
     bare call (#7082): with the cfg off, `T::name` can reach a trait
     default the index never sees. A bare `name(..)` still never names the
     associated owner (shape 1 above).
     A test beside the type in the owner's own file is the second
     admitted placement (#17892), since the usual unit-test layout
     (`mod tests { use super::*; }`) neither sits at the file's top level
     nor imports `T` by crate name. The file must spell exactly one
     `struct`, `enum` or `union T`, as a module-level item, and no
     `trait`, `mod` or `type` alias of the name and no rename to it; or it
     declares none and its root takes `T` from the ancestor root that
     declares it (#21297, the production scope above), and that root is then
     the declaring module. The
     test's module is the declaring module with no `use` binding `T`, or a
     direct inline child of it that takes `T` through a `use super::*;`
     glob or one plain `use super::T;` and no other `use` binding `T`. An
     explicit item beats every glob and the prelude, and a second glob
     that delivered another `T` would make the name ambiguous, which does
     not compile. A module-level macro invocation or definition in the
     test's module that mentions `T` refuses (it may emit a declaration
     ripr does not read), as do a `use` binding `T` in the declaring
     module, a `cfg`-conditional glob or import of `T` in the test's
     module, a test `fn` nested in another `fn`, a deeper nesting, a
     declaration in another
     module reached through a re-export, a doctest and a generated
     property test. The body rules above (no `use`, item of `T` or macro
     mentioning `T` in the body) and the owner-side cfg rule stay.
Replaced whole-body constant (#14852). A changed `return_value` tail with
no text cue for a returned value (`false`, `!true`, `vec![]`, `'a'`) gets the
owner's returned-value sink and a complete direct-return witness only when
the owner's whole body is that one constant expression on both sides of the
diff. The base side is never the probe's paired removed line: it is the
function the shared base-owner identity
(`analysis::diff::verified_base_owner`) verifies as the same item. Its node
spans the reconstructed old lines between the new item's unchanged first and
last lines (attributes included), it has the same qualified path (every
enclosing module, impl, trait and function header with its attributes, plus
its own name and outer attributes), it is the only function of that name
under its attribute-free path on both sides (so `cfg` twins and twin modules
refuse), both sides parse cleanly, and no added line falls on an enclosing
header or on its attributes or signature. The parent's out-of-line `mod`
declarations count too, matched by name against every component of the owner
file's path: an added or removed line on such a declaration, its attributes,
an inline module header enclosing it or an inner attribute of its file, or on
any `#[path]` declaration, refuses. A diff that swaps two scopes', `cfg`
twins' or `#[path]` targets' functions therefore refuses. Any other
difference inside the item (comments included) refuses, and so does a gate:
a `cfg` or `cfg_attr` on the function, an enclosing item, the file, a
matching `mod` declaration, an item enclosing it or its declaring file, or
a `#[path]` declaration that may reach the owner (below). A constant is built only from `bool`, integer,
byte, `char` and string literals, `!` on a `bool`, `-` on an integer, the
`bool` operators `&&`, `||`, `&`, `|`, `^`, `==` and `!=` (integer `==` only
in `i8` range), parentheses, arrays and an unrebound bare `vec![..]` (not the
repeat form); a name, path, field, call, cast, block, float or other macro on
either side refuses. A `vec!` tail also refuses when the new-side workspace
may rebind `vec` or a standard assertion macro, or when the base side of any
changed Rust file may: a binding site in its reconstructed base side, a
removed line naming `macro_use`,
`macro_rules`, `extern crate` or `no_implicit_prelude`, or a base side that
cannot be reconstructed (the diff parser registers no section for a deleted
file, so a deleted file is seen only through such a removed line in a
surviving file). Both constants fold, and the two values must differ
provably: unequal `bool`, `char`, byte or string values, integers both in
`i8` range, or collections of another length or with one provably different
element. Equal folds (`false` → `!true`) refuse. The sink carries the raw
tail text. Whether a related test pins the returned value stays the owner
pin's decision, so a bare call reads `reachable_unrevealed`.
Unit variant tail (#15274). A whole tail spelled `Enum::Variant` (two plain
segments, no `Self`, `self`, `super` or `crate` qualifier, no generic
argument or attribute) folds only as a whole tail, never inside another
constant. It is admitted as a replaced constant only when both sides are
such tails of the same `Enum` with different variants, and the owner's file
declares exactly one `enum Enum` with both as unit variants and nothing else
that could give the name another meaning (another item of the name, a
rename, a non-local import or glob, or an item-position macro naming it,
the shared `test_stub::match_inputs::unit_variants` reading). No `const`,
`static` or `fn` in the file may be spelled like either variant, so an
associated item cannot stand behind the path. The enum must also carry a
plain `#[derive(..)]` naming both `PartialEq` and `Debug` (bare or as a
`std`/`core` path), with no `use` in the file importing either name: a
derived `PartialEq` compares variants and excludes any hand-written
`impl PartialEq for Enum`, whose `eq` could answer `true` for every pair
(the RIPR-SPEC-0228 hazard). A variant replaced by a literal or by another
enum's variant, a tuple variant, an enum declared in another file, a
hand-written or `cfg_attr`-gated equality, and `Self::Variant` refuse.
An `assert_eq!(owner(..), Enum::Z)` against such an owner whose whole body
is `Enum::Y`, with `Z` another unit variant passing the same reading, is a
contradicted exact-value assertion (the test fails on the current owner), as
an integer literal the owner does not fold to is: a pin on a third variant
withholds credit (`infection_unknown`) instead of reading `exposed`.
In every other assertion shape (a let-bound result, reversed operands, a
qualified call or path), a return-value probe whose old and new text are two
variants `Enum::Old` and `Enum::New` is confirmed only by an assertion whose
compared operands name one of them (a message or its format arguments pin
nothing); sharing the enum name alone (`Level::Off`) leaves observation
unverified, so the finding stays `weakly_exposed`. That textual rule also
leaves a correct pin unconfirmed when the operand reaches the variant
through a binding (`let want = Level::Debug`), a glob import (`Debug`), a
type alias or a `{:?}` string: a known under-credit, not a false promotion.
Unit tail statement block (#15459). An owner with no `->` return type whose
tail is a block (plain, `unsafe`, `async`, `const` or labelled) with no tail
expression, because its last item is a `;`-terminated statement, yields `()`
and gets no `return_value` probe; its statements keep their own `side_effect`
and `call_deletion` probes. A tail block that ends in a value expression, and
any owner with a return type (`-> ()` included), keeps the tail probe.
Bounded Result.map rewrite (#9870). A changed return tail whose whole owner
body rewrites `Ok(f(self.read(args)?, rest))` to
`self.read(args).map(|v| f(v, rest))` completes its forwarding witness. The
same-file `self.read` declaration must be uniquely established and synchronous,
in the owner's exact lexical impl or trait block with the same plain receiver
form (`self`, `&self` or `&mut self`). Conditional declarations or enclosing
scopes, typed or mismatched receivers and separate impl blocks refuse this
bounded identity rule. It and the owner must return standard `Result`;
rebound `Result`, `Ok`, `Err`, `std` or `core` names and opaque imports refuse.
The callback must use
one plain binding exactly once in one unconditional expression, optionally in
a block with no statements. Replacing that binding by the exact receiver plus
`?` must reconstruct the former `Ok` payload token for token. A matching `Ok`
owner-return pin establishes callback execution separately for each observing
test; an `Err`-only assertion, a reach-only sibling or a deferred assertion
cannot borrow that provenance. An unrelated assertion on a helper named in the
callback cannot confirm aggregate discrimination either. This rule requires the
direct owner-return Ok pin; generic helper-entry pins do not establish callback
execution. Unknown declaration provenance, including same-line ambiguity, refuses. Discarded, recomputed or constant callback
results, changed payloads, multiple binding reads, `move`/async callbacks,
chained adaptors, aliases, `map_err` and unpaired rewrites retain the previous
reading. This bounded rule does not change base-deleted findings or establish
general combinator, callback or mutation adequacy.

3. Return path. The changed expression must be the owner body's tail (or
   its final `return <expr>;`), and it must evaluate all of its parts on
   every input: no closure, `|=` or non-binary `|`, no `&&`/`||` (except
   the pure chains in "Short-circuit tails" below), no `if`, `match`,
   loop or `break`, and no combinator that skips its argument on some
   inputs (`map_or`, `unwrap_or`, `and_then`, `then`, ...). With
   `x.map_or(0, |v| v * 3)` changed, `assert_eq!(f(None), 0)` never runs
   the changed closure. A binary bitwise `|` (#6675) evaluates both
   operands on every input, like `&`, `^`, `<<`, `>>`, `+` and `*`, so
   `u16::from(lo) | (u16::from(hi) << 8)` is unconditional. A `|` counts
   as binary only when it directly follows a completed operand token: an
   identifier or number other than `async`, `break`, `else`, `in`, `let`,
   `move`, `mut`, `return`, `static` or `yield`, or a `)`, `]` or `?`. A
   closure's opening pipe never does (`f(|x| ..)`, `move |x| ..`,
   `Foo { f: |x| x }`, `[|x| x]`), so a closure fails this general gate.
   The bounded literal receiver projection in RIPR-SPEC-0240's fixture
   receiver rule (#9766) has its own owner/data gate; arbitrary helper
   bodies and other receiver pipelines remain refused. A
   `|` inside a macro invocation's arguments
   (`matches!(k, A | B)`) or in a tail holding a `let` may separate pattern
   alternatives, which short-circuit, so it is never binary. With a paired
   old text, only the changed part of the tail is held to this rule
   (Unchanged closures in a returned tail, below). When the owner has no `?` and no other
   `return`, any pinned value came through it. Otherwise the changed
   expression must be one `Ok(..)` (or `Some(..)`) constructor, the only
   one in the body, every other `return` must build `Err(..)` (or `None`),
   and the pinned value must itself be `Ok(..)` (or `Some(..)`). The mirror
   case covers a changed early `return None;` (or `return Err(..);`): it
   pins only when it is the body's one `return` of that value, every other
   `return` and the tail build one `Some(..)` (or `Ok(..)`) call, the body
   has no `?`, no `return` sits in a closure, `async`/`const` block or
   nested `fn`, the changed value evaluates all of its parts (no `if`,
   `match`, `&&`/`||` or skipping combinator, as for the tail), and
   the pinned value is exactly `None` (or an `Err(..)` call). bytesize's
   `as_whole_units` (`return None;` beside a `Some(self.0 / unit)` tail) is
   the motivating shape. ripr files a changed `return Err(..);` as both a
   `return_value` and an `error_path` probe; this gate admits both, and
   their pin is an `exact_error_variant` assertion such as
   `assert_eq!(check(20), Err(String::from("big")))` (RIPR-SPEC-0231
   example 5). An `error_path` probe gets an established return path only
   on an early `return Err(..)` or on the owner's tail, under the same
   rules as a `return_value` probe there; on any other line (a `let`, a
   `map_err(..)?` statement) it gets none. The expected `Err(..)`,
   `Ok(..)`, `Some(..)` or `None` resolves in the test's scope, so a test
   file that declares, binds or imports that name by name refuses the
   pin. A test file's glob import does not: `use super::sub::*;` in a test
   module is routine, and refusing on it withdrew credits the corpus pins
   (`cell-0197-ok-return-path`). The same holds the other way round for a changed
   early `return Some(..);` (or `return Ok(..);`): every other `return` and
   the tail are exactly `None` (or one `Err(..)` call), and the pinned value
   must be `Some(..)` (or `Ok(..)`). A `?` builds only `None` (or `Err`), so
   it is not a second source here. Because the other exits are read by
   their spelling, an owner file that binds either name the gate relies on
   (`Some` and `None`, or `Ok` and `Err`) as a value (a `const`, `fn`, pattern binding or import, or a glob it
   cannot see through) refuses an early `return Err(..);`, `return Some(..);`
   or `return Ok(..);`. An early `return None;` keeps its earlier rule: it
   does not read the binding scan, so an owner file's opaque glob does not
   withdraw a pin it already earned.
   A changed whole decimal scalar literal exit — an early
   `return <lit>;` or a scalar tail — beside early returns that each build a
   different whole decimal scalar literal is the owner's only source of
   `<lit>` (#13037 Defect A): every other exit would return its own
   distinct literal and fail an exact pin at `<lit>`, so a passing pin on an
   owner call proves the changed exit ran. This early-scalar gate reads both
   directions (the changed early return and the changed tail) and stays fail
   closed: a second exit producing the same literal (a duplicated `return
   0; .. 0`), a parameter or computed exit (which may alias `<lit>` for an
   input the gate does not read), a `?`, a `return` inside a nested closure,
   an unbounded macro, or a conditionally-evaluated changed value refuses
   the pin. A pin whose expected value is a sibling exit's literal does not
   confirm the changed exit's probe: only the pin at `<lit>` observes it.
   A zero-fee `return 0;` beside a parameter or computed tail keeps the
   existing under-credit, since a passing pin at `0` there never proves the
   changed exit ran (boundary-input evaluation remains a later authority).
   A bare `None` (or `Ok`, `Err`, `Some`) in a `match` arm or `if let`
   pattern names the variant, since a pattern may not shadow it (E0530), so
   it is not such a binding unless the file carries a
   `#![no_implicit_prelude]` attribute (a comment naming it does not count). The propagation witness of a changed
   `return Some(..);` (or `Ok(..)` / `Err(..)`) around a call-free payload
   completes only when the owner's return sink is that same constructor on
   the changed line, so an identical value returned elsewhere is a
   different exit; a returned call result stays a candidate. An owner
   body that invokes any macro outside a fixed non-returning set
   (`assert!`, `format!`, `panic!`, `vec!`, ...), however it is spaced
   (`ensure !(..)`), leaves the return paths unestablished.
4. Macro binding. The existing non-returning standard-macro vocabulary is
   reused for test bodies; any other invoked macro may hide an early exit
   and refuses the pin. Only bare standard names qualify, plus a
   `std`/`core`-rooted `assert_eq!` whose root rule 1 proves unrebound;
   other qualified paths stay unknown because their roots can be rebound.
   `env!` and `option_env!` are in the set (#14116): each expands to a
   literal read from the build environment, so neither can leave the test.
   `use std::env;` (or `core::env`) binds that standard macro too, so it is
   not a rebinding while the standard root is unbound. A plain import that
   binds the root name itself (`use other::std;`) takes the root over, so
   `use std::env;` then refuses; any other import, definition or
   macro-argument mention of the name still refuses.
   `include_str!` and `include_bytes!` join them on the same terms: each
   expands to a literal read from a file at build time, so its arguments
   are a path expression and a mention of `env` there
   (`include_str!(concat!(env!("CARGO_MANIFEST_DIR"), ..))`) defines
   nothing. A local definition or non-standard import of either name still
   refuses.
   Escape keywords or nested/ambiguous invocation syntax in opaque macro operands
   also refuse it; nested expansion is not interpreted, except that a bare,
   unqualified nested `matches!`, `format!` or `vec!` expands to one call
   over operands the scan already reads, so it is admitted and its name
   joins this binding check (see "Literal `matches!` pins", "Rendered scalar
   pins" and "Exact projections"). In a test's own assertion context the
   compile-time literal built-ins (`concat!`, `env!`, `option_env!`,
   `stringify!`, `cfg!`, `line!`, `column!`, `file!`, `module_path!`,
   `include_str!`, `include_bytes!`) are admitted the same way (#14116):
   each expands to a literal, and their names join the binding check. The
   binding-blind callback-helper scan and the owner-side return scan keep
   refusing them nested, and the owner-side scan keeps refusing the include
   pair at any position. A path before the nested name (`std::format!`) refuses; inside
   a token tree `::` lexes as two `:` tokens, which count as a path. Any visible
   workspace definition/import binding of a trusted macro, a foreign glob,
   `macro_use`, `no_implicit_prelude`, or macro-generation arguments naming a
   trusted macro used by that test refuses the pin. This scan
   includes other indexed files because textual macro scope reaches child
   modules. Workspace-owned globs remain supported only when that scan finds
   no competing binding. A plain, unrenamed two-segment import of a trusted
   macro at the root that exports it (`use std::vec;`, `use alloc::vec;`,
   `use core::assert_eq;`; `vec`/`format` from `std` or `alloc`, the
   assertion family, `matches`, `panic` and `unreachable` from `std` or
   `core`) binds the standard macro rather than a competing one, when the
   root is not shadowed in the file and the manifests prove no dependency,
   package or patch takes the root name (#15263). Renames, longer paths,
   `crate::`/`self::` paths and a root a crate does not export the macro
   from (`use core::vec;`) still refuse. The scan conservatively ignores visibility/cfg
   refinements, so unrelated same-name definitions can cause under-credit.
   Other trusted names unused by the test do not defeat its pin (for example,
   an unrelated `std::fs::write` import does not defeat a plain assertion). It is not
   macro expansion or full name resolution.
5. The existing owner-binding defeats still apply: a foreign same-name
   import, a same-named function in the test's own package when the owner
   lives in another package, and the exact variant when the changed
   expression constructs an error variant.
   An import is not foreign when its first segment names the owner's own
   library from the test's crate, as the manifests declare it. The owner
   file must compose (through its `mod` declarations) under its package's
   default library root, `src/lib.rs`, with no `[lib] path` and `autolib`
   not turned off. Then either the test is in the same package (the
   `[lib]` name, else the package name), or the test's nearest manifest has
   a `[dependencies]` or `[dev-dependencies]` entry (also spelled
   `dev_dependencies`; `[target.*]` tables included) whose `path`, directly
   or through `[workspace.dependencies]` for `workspace = true`, resolves to
   the owner's package directory. A `package =` rename must name the
   owner's package and imports under its key; without one the key must be
   the package name and imports under the library name. Target tables are
   read without their `cfg` predicates, so a name that any other entry
   (in any table) binds to another package is ambiguous and stays foreign.
   A `git` or
   `registry` key, a `package.workspace`, a `[patch]` entry for the name or
   any `[replace]` between the test and the root, and a `.cargo/config`
   between either file and the analysis root that mentions the name or sets
   `paths`, `[patch]`, `[source]` or `include` leave the import foreign
   (configuration above the root or in `$CARGO_HOME` is not read). A test
   in the owner's own package whose dependency key is the library name
   also leaves the import foreign, and so does any sign that the library
   may export another item under the callee's name: a `pub use` in a
   library file that names the callee or globs, unless its path is rooted
   at `crate`, `self` or `super` and passes only through modules the
   library declares that no `use` or `extern crate` in it also binds,
   checked for every path inside a brace group. A path that starts at a
   module its own scope declares without a `cfg` (`mod file; pub use
   file::free;`) reads as `self::file::free`, since that module comes
   before an outside crate of the name; in edition 2015 only at the top
   level of the crate root (#22613). Alias paths
   (`use fastscore as fs; pub use self::fs::score;` and
   `pub use self::{fs::score};` are refused, even beside an unrelated
   `mod fs`); a library `const` or `static` of that name; an `include!` in
   a library file or an unresolved include anywhere; or a file under the
   package's `src/` whose crate root is not established. None of these signs
   counts when the crate root names the callee itself (#23435): it declares
   it, or has one plain `pub use cap::Cap;` from the file of a module it
   mounts, and that file declares it. An explicit name hides a glob's, and a
   second one does not compile. No `cfg` may stand on any of these items, and
   the test's file may reach the name only as `krate::Name`, with no glob
   import in a block or an inner module that could hide it (`super::*` and
   the standard library's aside). The same
   own-crate reading serves every consumer of the same-name import defeat
   (the reveal-side owner binding, RIPR-SPEC-0229 arm withholding and tuple
   match observations), as the root package's names already did. So
   `use pricing::score;` in a sibling member that depends on `pricing` by
   path pins `score`, and the same line under a `pricing` key that names
   another package does not.
   A type that a second workspace library hands on (#22730) is not foreign
   either: with one plain `pub use base::Plan;` (or `base::plans::Plan`) in
   the root of `facade`, `use facade::Plan;` in a test names the type of
   `base`, and its methods pin. The manifest of `facade` must give the name
   `base` to that crate, the import may carry no alias and no `cfg`, the root may
   hold no glob import, `facade` may hand on no other outside item of the
   name, and the workspace may declare one type named `Plan` only.
6. Clone field pins (#6692). A `field_construction` probe on field `f` of
   a hand-written `impl Clone for T` is confirmed by
   `assert_eq!(recv.clone(), recv)` (either operand order). The owner is
   `clone` with a `self` receiver in an `impl Clone for T` block whose
   trait is the standard one (bare `Clone`, `std::clone::Clone` or
   `core::clone::Clone`, the latter two only while no workspace file renames
   an item to `std`/`core`; `impl dupe::Clone for T` is refused, and so is an
   owner file that imports, globs or renames `Clone` from elsewhere) and
   whose self type has no generic arguments (`impl Clone for W<Foo>` is
   refused), and the
   changed line lies in a `T { .. }` or `Self { .. }` literal that is the
   body's whole tail and only exit: no `?`, no `return`, no macro outside
   the non-returning set, and no part evaluated only on some inputs (rule
   3's tail gate). `T` is declared once in the workspace with
   `PartialEq` in a plain `#[derive(..)]` list (not behind `cfg_attr`),
   carries no other attribute that may change equality, declares no generic
   parameter (type, const or lifetime: `struct W<String>` names a parameter
   `String`, and an instantiation-specific `impl` may stand beside the
   derive), has no path-qualified derive entry (`#[derive(foo::PartialEq)]`),
   does not also derive `Clone` (the hand-written clone may be gated beside
   it), and has no hand-written `impl PartialEq<..> for T` in the workspace
   (any `Rhs`). The declaring file may not import, glob or rename
   `PartialEq` from outside `std`/`core`/`alloc` (a shadowed derive macro),
   by the same reading as the field-type names below. `f` carries no
   attribute, and its type compares by value as RIPR-SPEC-0225 rule 4
   defines (a standard value type, a reference, tuple, array or standard
   container of such types, or a workspace type that meets these equality
   rules recursively, each with its own declaring file). Rule 4's standard
   containers are read here as `Option`, `Result`, `Vec`, `VecDeque`, `Box`,
   `Rc`, `Arc` and the `BTreeMap`/`BTreeSet`/`HashMap`/`HashSet`
   collections; a workspace type with generic arguments or parameters fails
   closed. A standard name must denote the standard type: a
   multi-segment type path must be rooted in `std`, `core` or `alloc`
   (`foreign::String` and `crate::String` are refused, and so is any root a
   workspace file renames to, `extern crate other as std;`), and the file
   declaring the field's type may not rename an item to the base name
   (`use x::Thing as String;`), alias it (`type String = ..;`), or name it
   or glob in a `use` rooted elsewhere (`use foreign::Vec;`,
   `use foreign::*;`). A `crate`/`self`/`super` or workspace-package `use` may
   bring only a workspace-declared type of that name, and a workspace glob
   counts only while no workspace file re-exports the name or a glob from
   elsewhere, renames to it or aliases it. The scan is file-wide, not
   per-module. A rename is an `as` inside a `use` or `extern crate` item, a
   macro invocation's arguments (a macro may expand them into a `use`) or an
   attribute; a cast (`letters as u32`) or a qualified path
   (`<Window as Clone>`) in plain code renames nothing (#7926). The changed line must be one whole field
   initializer at the literal's own brace depth: a field of a nested literal
   or an argument of a call within a field (`start: f(Raw { start: .. })`)
   is not the outer field's value. No workspace `trait Clone` may exist, the
   test's file may not import a foreign `Clone`, and no other `fn clone`
   with a receiver may compete. The test side reuses rules 1, 2 and 4 with
   two changes: the non-owner operand must be exactly the clone call's
   receiver, and that receiver must be built without the clone under test.
   Every `let` of it initializes it with a `T { .. }` or `T(..)` literal or
   a call to `T`'s one inherent constructor, and every field initializer or
   argument is a trivial expression: literals, `true`/`false`, constants and
   variants named by a path whose last segment starts uppercase
   (`u32::MAX`, `Kind::A`), `as` casts to primitives, and only the operator
   characters `+`, `-`, `/`, `%`, `&`, `^`, `<`, `>` and `=` (so `+`, `-`,
   `/`, `%`, `&`, `&&`, `^`, `<<`, `>>`, comparisons and a `&` reference).
   `*`, `|`, `!`, `?`, parentheses, brackets and braces refuse, and so does a
   call, method, macro, index, block, closure, deref, range, `..base`
   update or local binding
   (`Window::new(make(&base), 9)`, `Window { start: helper(&base), .. }`,
   `Window::new(s, 9)`): any of them may carry a wrong clone's output. The
   constructor's body must be nothing but a `Self`/`T` literal of trivial
   items over its parameters (field shorthand allowed); a body that calls a
   helper (`copy_of(&Window { start, end })`) is refused. No initializer
   mentions `clone`, `clone_from`, `cloned` or `to_owned`
   (`let w: Window = base.clone();` is refused, since an idempotent wrong
   field would survive the comparison); `Default`/`From` constructors are not
   read; and the test may not reassign the receiver, and no `mut` may
   precede its name (`let mut w`, `&mut w`, `ref mut w`): a field write
   (`w.start = w.end`), a `&mut w.start` borrow or a `&mut self` method call
   (`w.set_start(9)`) all need a `let mut` binding, so one alone refuses.
   Anything ripr cannot read fails closed: a lexical-fallback owner file, a
   duplicate declaration of `T`, generic arguments on a workspace field
   type, a UFCS `Clone::clone(&w)` call, or a receiver bound some other way.
   `assert_ne!`, a comparison with any other value
   (`assert_eq!(w.clone(), Window::new(3, 9))`) and a hand-written
   `PartialEq` give no credit. A confirmed clone pin clears the
   `FieldValue` missing discriminator for that probe only when reveal
   credits it: the pinning assertion matched in a test that may supply the
   oracle (not a name-only relation next to a reach-bearing test) and the
   pin remained after the foreign same-name import and cross-package same-name
   defeats (`RevealOutcome::owner_pin_credited`). The finding may then
   read `exposed`; no other family or oracle gains credit (the
   #6579 whole-object effect-observer gap is unchanged).
7. Pins equal to an operand (#7077). An exact pin on a constructed field
   cannot notice the field replaced by one of its operands when, for the
   pinned input, the field equals that operand. The changed initializer is
   `f: a <op> b` with two distinct plain identifier operands and one binary
   operator. Whitespace around that operator does not change the rule:
   `a + b`, `a+b`, `a+ b`, and `a +b` have the same operand discriminator.
   This does not admit compound operators, comments, calls, paths, unary
   operands or parentheses. Both operands are established primitive, so the dropped
   operator is a built-in one: a parameter of a primitive type, a `let`
   annotated with one, a numeric or bool literal, an arithmetic
   combination of established names and literals with the accepted operators
   and `as` casts to primitives, or a call whose every same-named
   function in the index is a free function without a self parameter and
   declares one bare primitive return (optionally behind one reference).
   Primitive spelling alone is insufficient: the declaration's actual source
   scope must not bind that type name through a generic parameter, nominal
   type, alias or unresolved import. Value parameters, locals, functions,
   constants and statics of the same name do not rebind the type namespace.
   Nested function/module declarations do not contaminate the owner's scope.
   Local value-binding evidence comes only from plain direct owner-body lets
   completed before the actual field. The currently initialized pattern and
   later lets cannot lend their types to that initializer. A let dependency
   requires a completed earlier binding or an established primitive parameter;
   the existing requirement that every relevant rebind prove primitive remains.
   Hoisted direct functions, constants, statics, unit/tuple constructors and
   unresolved matching imports or globs unsettle parameter-value evidence,
   including evidence borrowed through another let. Type-only aliases, traits,
   modules, enums and record structs do not rebind values. Established supported
   standard primitive imports retain their type-only identity. Unmodeled
   extern blocks and opaque item expansion refuse this proof. Thus
   nested functions, disjoint blocks and unused closures cannot establish or
   veto an outer value. Unread direct patterns, declaration-only bindings,
   let-else and attributed lets refuse this proof instead of silently keeping
   a parameter's earlier type.
   The constructed field must have the owner's direct statement-list context.
   A nested block, closure, match arm or binding-control expression can
   replace a value at that sink. This includes condition-side `if`/`while`
   let chains, before entering their body. Those contexts refuse this operand
   proof, including genuinely primitive nested constructions, rather than
   borrowing outer primitive evidence.
   Direct-body return, let and call wrappers introduce no additional binding
   scope and remain eligible. This is not general lexical value resolution.
   An annotation or cast uses only the lexical scopes enclosing its parsed
   type occurrence. A binding inside a disjoint block or unused closure cannot
   rebind that type; direct items in an applicable scope remain hoisted even
   when declared after the use. Callee returns use the callee's declaring
   signature scope. Opaque macros and attributes refuse this proof. A bare
   standard derive recognized by the shared attribute authority preserves it
   only with established same-file target-root and standard-root identity, no
   scoped rebinding of `derive` or its derive names, and no unresolved macro
   prelude or glob in the attribute's enclosing scopes. Custom, qualified or
   shadowed derives remain opaque; this does not evaluate macro expansion.
   A standard primitive import requires the
   existing closed manifest proof for its standard root, established target-root
   context in the declaring file, and source-scope refusal of root rebinding.
   Out-of-line files cannot establish the crate-root bindings of Rust 2015
   import paths and refuse this import proof. Arbitrary aliases (including genuine primitive
   alias chains), re-exports, opaque absolute imports and qualified type
   annotations remain unestablished; no alias-terminal or general type
   resolution is claimed.
   An unqualified call must be a direct function-body let initializer.
   Parameters, preceding destructured/raw/declaration-only lets, hoisted
   local items and imports of its name (or globs) refuse primitive proof.
   A later let, or the pattern currently being initialized, does not bind
   at the call. Opaque statement/item macros refuse proof, including explicit
   function declarations in their token trees. Other call scopes are unread.
   A qualified call such as `crate::shipping_cents(..)` is not shadowed by a
   local value named `shipping_cents`. Same-named associated functions and
   methods refuse proof even when their returns are primitive. This bounded
   check refuses local imports rather than resolving their targets, and
   refuses an unqualified name that a `use` in the owner's enclosing module
   or file binds (unreadable enclosing scopes refuse too); it does not
   resolve arbitrary module paths, globs outside the function body or expand
   macros. Anything else - a string, char literal or block
   comment anywhere in the owner body, a callee missing from or ambiguous
   in the index, a non-primitive return, a binding that is not established — keeps the
   credit: a custom type can overload the operator, and an overloaded
   operator may carry side effects that assertions on other fields
   observe (review of #7084). A `let` that rebinds a primitive-typed
   parameter shadows it: the name is not established up front, and the
   rebind must prove primitive itself (its own initializer may still
   refer to the parameter's value before the rebind). A sibling initializer of the same struct
   literal is `g: a` (or
   the shorthand `a`). A related test binds `q` once, straight from a call
   to the owner (`let q = quote(..)`; a second `let q` may shadow it and
   refuses), and holds both `assert_eq!(q.f, v)` and `assert_eq!(q.g, v)`
   with the same literal `v` (an integer with digit separators ignored, a
   string, a char or a bool; a name or call may differ between the two
   pins and refuses). For that input `f` equals `a`, so the mutant `f: a`
   passes those pins. When every exact pin on `f` in every
   related test is paired this way with the same sibling, the
   field-construction finding's discriminate stage reads weak with the code
   `field_pinned_equal_to_operand`, which names the operand the tests never
   vary, and that summary is the finding's missing evidence. Other mutants
   of the initializer (`a * b` to `a + b` with `b == 1`) may still be
   caught; the downgrade claims only the dropped operand. Any other mention
   of `f` in a related test (a pin with a custom message, another assertion
   macro, a value read out of the result, a second receiver pinning another
   value) keeps the credit. So does a related test that reaches the owner (it
   names the owner, or is related by a direct or helper owner call) without
   naming `f` (whole-struct equality, a snapshot, a helper that asserts), and a
   pinning test with a condition, match, loop, closure, early exit or `?`,
   where a pin may not run. A pinning test must hold only receiver bindings
   that are a bare owner call (no chained transform such as
   `.with_coupon(..)`) and assertions that call nothing and read receivers
   through plain fields: a helper inside an assertion, a
   whole-result check (`assert_eq!(q, expected)`, a method call, a helper
   such as `check_quote(&q)`), a second owner result, an attribute such as
   `#[cfg(..)]`, or the owner named in an assertion keeps the credit.
   Anything else ripr cannot read (a nested expression, a repeated
   initializer text) keeps it too.

7. Borrowed check-helper assertions (#6482). A test may borrow the
   `assert_eq!` of a test-local check helper it calls, so a table of pins
   written as `check_tip(40, 6, 46); check_tip(10, 0, 10);` over
   `fn check_tip(b: u64, t: u64, want: u64) { assert_eq!(with_tip(b, t), want); }`
   is admitted the same way as the assertion written inline. Rule 1 is applied
   across exactly one call, and every condition fails closed:
   - The test itself passes every rule-1 context gate (item ancestry, cfg,
     escape and macro gates, unique identity).
   - The test calls the helper as a bare single-segment path with no generic
     arguments (`check_tip(..)`, never `self::check_tip(..)`,
     `check_tip::<T>(..)`, a method, or text inside a macro operand), and that
     call is on the test's eager path under the same rule-1 walk as an inline
     assertion: not inside a loop, branch, argument, deferred closure or
     `async` block, after no root `return`, with no attribute. A `for` loop
     over a non-empty array (#5328, #14116) is an eager path here
     exactly as for inline assertions. A call inside any closure, even a
     directly invoked one, is refused: the helper-assertion producer never
     credits it to the test. One eager
     call is enough; further deferred calls neither add nor remove credit.
   - The call can only name the helper: exactly one `fn` of that name is
     visible anywhere in the file, and it is a direct item of the test's own
     module (or both are top-level items). The helper is either a
     `CfgTestModule` function or a top-level non-test `Production` function
     in a crate-root integration-test target (`tests/<name>.rs` or
     `tests/<name>/main.rs` relative to the nearest owning manifest,
     including `crates/*/tests/…` and a package nested under `tests/`
     such as `tests/harness/tests/…`, #7125). A nested package (nearest
     manifest is not the workspace root) is credited only when Cargo's
     metadata inventory lists that autotest as a libtest-enabled workspace
     test target, so `[workspace] exclude` and `harness = false` cannot
     become test evidence. A declared `[[test]]` with `test = false` or
     with `required-features` unmet under cargo defaults is skipped by
     `cargo test` and is not credited, including when the manifest spells
     `path = "tests/../tests/gate.rs"`. The skip is owned by
     `ManifestInventory` from cargo metadata's per-target `test` flag and
     default-feature `required-features` comparison, not a producer-local
     TOML matcher; unavailable metadata is not a skip (#7265, #7266,
     #7125). The same target stays live when every required feature is
     default-enabled. The
     producer does not reclassify that `Production` helper; it only copies
     the helper's calls and parser-backed assertions onto the calling
     test. A `Production` function in a production file, including a
     `src/tests/` module directory, a nested `tests/support/` file (including
     `tests/support/tests/`), and a
     helper in `benches/` or `examples/` (including `examples/tests/`),
     stay uncredited. An undeclared `tests/<name>.rs` file in a package
     that sets `autotests = false` is not a Cargo target; diff analysis
     drops it before helper crediting (#6965). Root-package autotest
     roots stay path-shape except an established `harness = false`,
     `test = false`, or unmet-`required-features` target; nested-package
     membership uses the existing
     Cargo metadata authority and fails closed when the probe is
     unavailable. A module item
     cannot coexist with a
     same-named import and wins over a glob. The test contains no `use` item
     and binds no name equal to the helper (pattern, parameter, closure
     parameter or nested item). A helper in a parent or sibling module, a
     helper only a macro generates, and a duplicate definition in another
     module of the file are refused.
   - The helper runs to its end on every call: no attributes other than
     `#[track_caller]`, no generic parameters or `where` clause, not
     `const` or `unsafe`, no `self` parameter, and no `return`
     anywhere in its body. An `async fn` helper only builds a future when
     called, so it is refused unless the test polls that future to completion
     wherever it names the helper (#20539): every mention of the helper's name
     in the test is the callee of a direct call that is the operand of
     `.await` (`check(10, false).await;`), outside any closure, `async` block
     or nested `fn`, and the helper holds no closure or `async` block of its
     own. One other mention (`let _ = check(..)`, `tokio::spawn(check(..))`,
     `let f = check(..); f.await`, a macro operand such as
     `tokio::join!(check(..))`) refuses the helper for that test. The
     helper-credit pass that lends the helper's calls and assertions to the
     test applies the same reading, so both refuse together. A `?` in its body is allowed only when every
     eager call of the helper in the test is the operand of a `?`
     (`check(..)?;` in a `Result` test, #14116): an error that skips the
     borrowed assertion then leaves the test and fails it, as a `?` in a
     root test does. One eager call that discards the result (`let _ =
     check(..)`, a bare `check(..);`) refuses the helper. A call whose
     result feeds a method or another call (`check(..).ok()`,
     `drop(check(..))`, `(check(..))?`) is not eager, so like any deferred
     call it neither lends nor refuses. A `?` inside a closure in the
     helper still refuses under the escape gate. A call whose arguments
     hold a `return`, `break`, `continue` or `yield` lends nothing, since
     an argument runs before the helper is entered and may leave first
     (#16215 review); this applies to every helper call, not only `?`. It passes the same escape gate as a test
     (only the trusted standard macros, no `break`, `continue` or `yield`) and
     the same item-context and cfg gates, and the macros it invokes join the
     workspace macro-binding check of rule 4. A scoped binding (a
     `macro_rules!` or `use` inside the helper's own body) is checked at the
     borrowed assertion's line as well as across the test's span, since the
     helper's scope never overlaps the test's.
     An explicit return type is allowed (#7818): a synchronous call runs the
     panic assertion even if the caller discards a returned `Result` or
     `Option`. This lends only the `assert_eq!`, never the returned value or
     error. A `return`, an opaque `ensure!`/`bail!`, and a `?` whose error a
     call site may discard still refuse the helper; rule 7a's separate fallible-literal grammar is unchanged.
   - The assertion sits on the helper's own eager path and is uniquely
     identified by its line and text, as rule 1 requires within a test.
   - The assertion must also reach the test's oracle facts through the
     index's same-file helper crediting (`facts/test_helpers.rs`). Both
     authorities must agree; the admission adds no assertion to a test.

   For the owner-return pin, a borrowed assertion qualifies only through a
   bare call. A method call is refused, because the receiver's type would be
   read from the test's bindings, which do not bind the helper's parameters.
   The rule-2 bare-call binding defeats apply to the helper's text too
   (parameters, `let`, `for`, closure and match patterns, nested `fn`, macro
   operands), and the calling test must not mention the owner's name at all,
   so no call-site argument can feed the owner's own value back as the
   expected one (`check_tip(40, 6, with_tip(40, 6))`). The helper names the
   owner exactly once, in its asserted call: the test-body self-comparison
   scan never reads the helper, so `let e = with_tip(b, t);
   assert_eq!(with_tip(b, t), e);`, an alias `let w = with_tip;` or a second
   `super::with_tip(..)` refuses the loan. Rule 3 is unchanged:
   an owner with other exits still needs an `Ok(..)`/`Some(..)` expected
   value, which a helper parameter is not, so such a pin stays refused.

   Decision rationale. Refusing every out-of-body assertion was correct while
   nothing established that the helper ran. The narrowest sound extension
   reuses the existing execution walk twice (the test's call, the helper's
   assertion) and adds a resolution gate that rests on two Rust rules a parser
   can check without name resolution: a module item conflicts with any
   same-named import in that module, and a function body with no exits, loops
   or untrusted macros runs to its end. Following helpers further (helpers of
   helpers, cross-module or cross-file helpers, generic helpers, helpers with
   early exits, calls in a loop other than over a non-empty array) needs value, dispatch or loop-count
   reasoning this bounded query does not do, so those shapes stay refused
   rather than approximated. The decision stays in the existing owner-pin
   owner (`syntax/owner_pin.rs` for context, `classify/owner_pin.rs` for the
   pin), so every family that consumes the shared admission (`return_value`,
   `error_path`, `predicate`) sees one answer.

### Rule 7a: a fallible literal check (#4478)

A bounded extension separate from accepted rule 7.
This slice targets only a parameterless free owner with an unconditional `u8`
literal tail, observed through one test-only helper. The frozen acceptance is
UB-review `03f351a1e32bba33dbe5090fb428143e85ee3b21`,
`fixtures/ripr-shadow-813/helper-exact`: the owner returns `7`, the helper
binds `let actual = super::answer();`, checks `ensure!(actual == 7);`, ends
in `Ok(())`, and the collected `Result<()>` test ends in `check_answer()`.
The helper and test are top-level items in the out-of-line module declared by
`#[cfg(test)] #[path = "test_support.rs"] mod tests;` in the library root.

The initial adapter admits a standalone owning package at the analysis root.
Its library root has exactly the owner and one module declaration; the child
file has exactly the canonical import, helper and test. Additional declarations,
workspace-member ownership and unrecognized token forms yield no receipt. This
closed grammar is intentionally narrower than general helper admission.

All premises below must come from the same immutable index and dependency
snapshot; a strong related oracle never substitutes for a missing premise.

1. Owner/value identity. The parser uniquely identifies the changed owner's
   whole function, its `SymbolId`, source file/body digest and exact literal
   span. Its signature has no parameters, generics or receiver and explicitly
   returns primitive `u8`; its complete body is one decimal integer literal
   in `0..=255`, optionally suffixed `u8`. That expression is the probe's
   changed expression and exact location. No attributes may conditionally
   replace the owner, and no lexical fallback, early exit or macro participates.
   A local return sink must belong to that same owner and literal span. Equal
   numbers at other locations, in siblings or in expected operands grant nothing.
2. Module/call identity. The helper and collected test are unique, ordinary,
   non-async, parameterless, non-generic top-level functions in the same file.
   The helper's established source role is `CfgTestModule`. For the initial
   out-of-line shape, existing `role_provenance` must contain exactly one
   resolved `Module` edge from the owner's library root to that file, with
   `requires_test = true` and no unresolved reason. Reparse and bind its parent
   declaration coordinate, module name and exact literal `#[path]` target;
   both the declaration and file/module attributes pass existing test-build
   availability gates. `super::owner()` at the child's file root then names
   the uniquely declared owner in that exact parent module. No re-export,
   alternate parent, include edge, nested module, raw path, conditional path,
   competing owner item/import, alias or unresolved composition qualifies.
   The test's bare helper call must name that sole same-module helper; existing
   parameter, pattern, local item, import and macro-binding defeats still apply.
3. Library/macro identity. Initially accept only the canonical external
   `anyhow` package version `1.0.100`, registry source
   `registry+https://github.com/rust-lang/crates.io-index`, and lock checksum
   `a23eb6b1614318a8071c9b2521f36b424b2c83db5eb3a0fead4a6c0809af6e61`.
   A bounded read-only `cargo metadata --offline --locked --format-version 1`
   dependency receipt must resolve the owning package's nonoptional regular
   extern binding `anyhow` to that exact package ID; spelling or a manifest
   version requirement alone is insufficient. When Cargo itself refuses that
   query with an exit code, repeat it once with `--filter-platform` and the
   host triple `cargo -vV` reports: offline metadata for every platform needs
   locked packages that a build on this host never downloads. The filter drops
   only edges and packages no host build uses. A conditional declaration of the
   dependency stays listed and stays refused, and the lockfile, checksum and
   resolved-edge checks are the same. When no host answer exists, the first
   refusal stands. Before the first query, capture both
   legacy `config` and `config.toml` at every `.cargo` directory from the query
   working directory through its filesystem ancestors, plus both files in the
   effective `CARGO_HOME` (or Cargo's default home). Use Cargo's canonical
   resolver, including OS-home discovery when home environment inputs are
   absent and default-home fallback for an empty `CARGO_HOME`; resolve relative
   homes at the metadata query's working directory. Discovery never forwards
   ambient environment to a quarantined child or prepares registry dependencies.
   Bind present bytes and absent-file identities; unreadable files, indeterminate home/ancestry or
   unresolved config paths refuse the receipt. Parse every present file, not
   just the winning precedence entry. Initially reject any `[source]`, `paths`,
   `[patch]` or `[replace]` entry, or config `[env]` entry setting a `CARGO_*`
   variable. Reject ambient `CARGO_SOURCE_*`, `CARGO_REGISTRIES_*` and
   `CARGO_REGISTRY_*` variables; never print their values. This intentionally
   refuses even unused alternate-source settings. A resolving metadata query
   runs `rustc` for target information, so a config found from the query
   directory through its ancestors (every file except the canonical effective
   home's own) also refuses when it sets `build.rustc`, `build.rustc-wrapper`,
   `build.rustc-workspace-wrapper`, `build.rustflags`, any `target.*.rustflags`,
   `include`, `unstable` or `host`, or an `[env]` key other than `TEMP`, `TMP`,
   `TMPDIR`, `RUST_BACKTRACE`, `RUST_LOG`, `RUST_MIN_STACK` or
   `RUST_TEST_THREADS` (ASCII case-insensitive): the analyzed tree must not
   choose a program, flag or environment the query runs (#15247). The metadata command has no
   `--config` arguments; an analysis requiring unobservable consumer CLI config
   overrides is outside this slice. Cargo's executable and ordinary registry
   cache integrity remain stated instrument assumptions, not simulated proof.
   Snapshot effective-home and relevant environment/config identities before
   and after metadata; any change refuses credit. No renamed dependency,
   path/git package, replacement/patch in any owning/workspace manifest,
   alternate source or unresolved graph qualifies.
   One unconditional module import is exactly `use anyhow::{Result, ensure};`
   (member order immaterial), without aliases or globs. No item, import,
   `extern crate`, macro definition, local binding or opaque macro can compete
   with `anyhow`, `Result`, `ensure`, `Ok` or the helper/owner names in a relevant
   scope, including the declaring parent. Imported `Result<()>` then denotes
   this package's standard Result alias; `ensure!` denotes its condition-false
   early-Err macro. Other versions/import spellings remain unsupported. The
   dependency receipt states ordinary Cargo registry-integrity assumptions;
   it does not certify arbitrary cached or vendored crate bytes.
4. Helper-local observation. The helper's entire statement list is exactly
   one immutable simple `let actual = super::owner();`, followed by one
   message-free `ensure!(actual == <decimal u8 literal>);`, followed by tail
   `Ok(())`. The macro has exactly one condition argument and no message/format
   arguments: `ensure!(actual == 7, { return Ok(()); "ignored" })` can absorb
   the failure inside genuine anyhow and is refused, not analyzed as a guard.
   The expected literal is fixed independently of the owner, and its parsed
   `u8` value must equal the parsed owner-tail literal value from premise 1
   before any favorable receipt is constructed. Independence alone does not
   establish the right discriminator: owner `7` with expected `8` fails on the
   current source and passes after changing the owner to `8`. That inverted
   oracle supplies no new observation credit and no receipt-bound propagation
   witness. (Since #6617 the constant tail `7` completes its own propagation
   witness under "Constant owner tails"; that settles propagation only and
   grants this oracle nothing.)
   Value equality is checked only for this already source-bound literal pair;
   it is not token matching or credit for an unrelated equal number. The
   local's only references are its declaration and the whole left comparison operand.
   Parser identities bind the call, let, comparison and oracle line/text to
   this helper. No intervening statement, use, rebinding, mutation, borrow,
   conversion, second owner call, message argument, nested invocation,
   conditional, closure, attribute or additional return is admitted. Neither
   self-derived expectations nor unrelated numerically equal locals qualify.
5. Error forwarding/execution. The helper and test both return the verified
   imported `Result<()>`. The test's entire body is the sole tail expression
   `check_answer()`; it passes existing collected-test ancestry, availability,
   standard libtest and outcome-attribute gates. Cargo's target inventory must
   identify the declaring root as the owning library target with test collection
   enabled, and its parsed manifest must retain the default/explicit standard
   harness; `test = false`, `harness = false`, custom test frameworks and unknown
   target/harness identities refuse. Imported `anyhow::Result<()>` resolves to
   `core::result::Result<(), anyhow::Error>` in the verified package: ordinary
   libtest uses the standard Result Termination implementation, where unit Ok
   succeeds and a Debug Error fails. Neither a custom Result type nor a custom
   Termination implementation can supply this receipt. Thus a false comparison
   returns the helper's Err unchanged to that admitted test harness. Calls used
   as statements,
   dropped/bound Results, `.ok()`, `.is_ok()`, catches, conversions, `unwrap`,
   `?`, `return`, wrappers and additional statements are refused initially.
   Helpers classified Production remain refused even if a filename or local
   `#[test]` resembles the accepted module.
6. Evidence/consumers. Produce one internal fallible-check receipt binding
   owner/helper/test SymbolIds, source/body digests, module declaration/call/let/
   assertion spans, the parsed owner-tail/independent expected literal pair
   and its required equal-value check, and the resolved package,
   manifest, lock and dependency-configuration identities. Only an exact match
   of this receipt's test and oracle supplies owner-bound observation and
   discrimination. A dedicated literal-tail adapter may establish a DirectReturn
   witness for this exact owner/probe/sink; it requires the complete receipt,
   embeds its provenance and recomputes the witness digest. A separate validation
   digest binds exact source bytes/spans; the existing semantic digest retains
   normalized owner/value relationships without adding line coordinates. Both
   identities are validated against current inputs before credit or reuse.
   This adapter does not alter
   `current_path_witness`, `semantic_tokens` or numeric-token heuristics. No
   receipt completes a witness for another owner, location, oracle or test.
   Favorable classified caching requires all receipt inputs in its validity
   identity; otherwise this narrow result must bypass classified reuse. A
   generation bump alone cannot make changed dependency inputs safe.

Compiler-flag boundary: ambient `RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS`
and readable Cargo configuration flags are identity-bound, but their compiler
semantics are not interpreted. A changed flag input invalidates receipt/cache
currentness; hashing does not establish that arbitrary flags preserve execution
or qualify a compiler wrapper, custom sysroot or nonstandard harness. The adapter
assumes ordinary Rust/compiler/libtest semantics in addition to Cargo executable
and ordinary registry-cache integrity. Independent review reported three harmless
flag controls preserving the 7-to-8 discriminator and no reproduced flag-based
false promotion in this closed grammar. Other flag combinations remain untested;
that discussion is not resolved by these limited observations. Installed
comparison receipts must name their actual flag context and retain this limit.

Acceptance/control matrix:

| Subject | Runtime with answer 8 | Required static result |
| --- | --- | --- |
| Frozen helper-exact, unchanged source/patch/manifest/lock | one test fails | answer `exposed`, complete digest-valid owner/value witness, no gap |
| Inverted literal oracle: current owner 7 with fixed expected 8 | one test passes (current owner 7 fails) | no favorable receipt, new observation credit or receipt-bound propagation witness |
| Frozen helper-no-oracle | one test passes | retains `reachable_unrevealed` |
| Frozen helper-self-expected | one test passes | no new receipt, retains non-exposed |
| Frozen production-lookalike | one test fails | answer retains `reachable_unrevealed`; production subjects retained |
| Shadowed ensure, an ensure message with `return Ok(())`, skipped/helper-local closure assertion, or swallowed helper Result | one test passes | no new receipt or exposure |
| Shadowed owner, rebound actual, unrelated equal numeric local/sink | one test passes | no new receipt or exposure |
| Aliased/unresolved owner or macro/import/dependency identity | may fail | no new receipt or exposure |
| Workspace/ancestor/CARGO_HOME/env source replacement, unreadable config or warm-cache config mutation | may pass | no new receipt or exposure, including canonical-looking metadata/lock identities |
| Refused/ambiguous out-of-line parent, disabled/ignored/panic-expected test, custom Result/Termination or non-libtest target | not reliable | no new receipt or exposure |
| Existing rule-7 assert_eq helpers and numeric assert_eq control | matched controls retained | accepted admission unchanged; no generic numeric propagation change |

Implementation and validation obligations:

1. Retain the frozen nine-case static/runtime receipts and add the exact positive
   public-API discriminator first. Observe its intended non-exposed-versus-exposed
   failure on `601c89c19b4f7a741fc270ff0ff182be3dfce637`, with all refusal
   controls and dependency/module setup assertions present. Add the inverted
   oracle refusal discriminator with matched runtime subjects: owner7/oracle7
   passes, owner7/oracle8 fails, and owner8/oracle8 passes. Changing only the
   expected literal from 7 to 8 in the indexed baseline must refuse the new
   receipt, including after a favorable warm-cache result.
2. Extend the existing owner-pin owner with private bounded extraction and
   composition modules under `syntax/owner_pin/` and `classify/owner_pin/`.
   Reuse cfg/source-role provenance, body identity and call-binding defeats;
   do not broaden `plain_check_helper` for this fallible adapter or the existing
   helper producer. Rule 7's later explicit-return panic-assertion extension
   (#7818) does not admit fallible macros here.
3. Add a lazily memoized dependency-identity query under `analysis/workspace/`,
   bounded to structurally eligible shapes and using the existing deadline,
   output budget and process policy. Failure yields no receipt, without fetching,
   running package code or changing manifests/locks. Add its exact process site
   to the existing policy allowance, with a refusal/runtime control.
4. Add the receipt-bound literal adapter in `classify/propagation_witness.rs`;
   wire the same receipt into `OwnerReturnPin`/`ReturnOracleAdmission` and
   `classifier/evidence.rs`. Keep evidence digest validation, stage decisions,
   oracle-strength classification and generic numeric matching authoritative.
   Update classified cache validity/generations in `seam_cache.rs` and document
   the affected internal witness/cache contract in `docs/OUTPUT_SCHEMA.md`.
5. Extend `tests/owner_pin_execution.rs` and the owner-pin/witness unit suites;
   register new discriminators in traceability and the exposure-honesty corpus.
   Require frozen exact CLI JSON/badge output end to end, actual runtime controls,
   helper-suite preservation, warm-cache dependency/source mutations, golden
   blast-radius and focused policy checks before a coherent implementation draft.
   General oracle-strength work (#6764/#6670) remains with its existing owners.

### Constant owner tails (#6617)

Rule 7a's literal adapter stays the only route for its fallible helper
shape. Separately, `constant_tail_witness` in
`classify/propagation_witness.rs` completes a DirectReturn witness for a
`return_value` probe when all of these hold:

- the owner's whole body is one tail expression with no statement;
- that expression is built only from literals, unary and binary operators
  and parentheses (`42`, `40 + 2`, `-(1 << 3)`, `"ripr"`);
- its normalized text is the probe's changed expression, on the probe's
  line;
- the owner's local return-value sink has that same text on that line.

Nothing sits between such an expression and the owner's return, so every
value it produces is the value the owner returns. Without this witness, an
exact pin such as `assert_eq!(answer(), 42)` on `fn answer() -> u32 { 40 + 2 }`
read as a false `weakly_exposed` gap, because a literal has no semantic
tokens to pair with its sink.

A name, call, method, cast, closure, macro, block, branch or preceding
statement anywhere in the body yields no witness (fail closed). The witness
settles propagation only; relation, activation and oracle strength keep
their own rules, so a weak oracle on a constant tail keeps its gap.
`current_path_witness`, `semantic_tokens` and the rule-7a receipt are
unchanged. Rule 7a's refusal controls therefore check that a refused receipt
grants no observation credit (`discriminate` is not `yes`) instead of reading
propagation, which the rule-7a fixture's constant `u8` tail now establishes
on its own.

A `cfg` gate may compile the changed owner out for a twin the related tests
run instead (#15104). Before any direct-return witness completes for a
changed whole-body constant tail, a bare-name tail, or a sibling whole-body
direct-return tail (a `format!` or `concat!` tail, a whole-body tail of fixed
value such as `Ok(2)` or `u32::MAX`, an admitted `Result::map` rewrite or a
scalar early return, #15198), the classifier asks
`diff::owner_may_be_swapped`, the new-side half of the shared base-owner gate
decision: a `cfg`/`cfg_attr` on the function, an enclosing item or the file,
a same-path same-name twin, or a gated or changed module declaration on the
owner's chain. When it answers yes, or when the source or the module
declarations cannot be read, no witness completes and propagation reads
`unknown` (`cfg_gated_owner`), so the finding reads no stronger than
`propagation_unknown`. A whole-body tail that computes its value (`x + 1`,
`x.map(double)`) asks the same question only when the owner's file holds
another function of the same attribute-free path (#15198): for a gated or
mounted owner with no such twin, the rules that read its tests and gates
decide. Every other probe in the owner asks it under the same condition
(#20366): a deleted call or a side-effect change in the twin a test build
leaves out is in no test binary, so its `call_deletion` and `side_effect`
findings read `propagation_unknown` (`cfg_gated_owner`) instead of taking
the credit of a test that runs the other twin. A file that does not spell
`fn <name>` twice holds no twin and is not parsed for one. Ungated owners, an owner beside an unrelated
`cfg(test)` module and a same-named function on another path keep the
credit. A `#[path]` module declaration gates the owners it may reach:
the file its relative literal names, resolved against the declaring file's
directory (case-insensitively, with a backslash read as a separator), any file under
that file's directory, where its own `mod` declarations resolve, except a
default crate root (`src/lib.rs`, `src/main.rs`, which no `mod` declaration
can move or compile out), and any file whose path spells the declaration's
name. A rooted or drive-qualified literal is opaque and gates every owner.
A target that is not a literal on a top-level out-of-line
declaration (an inline module's `#[path]`, a `#[path]` declaration inside
an inline module, a non-literal value, an empty literal or one ending in
`/`, a literal rooted at `/` or holding a `:`, as a drive does) gates every owner,
as does an unparseable declaring file. Limit:
the declarations inside a target file are not followed, so every file under
its directory is gated.

(#20462) An owner pin accepts a `cfg` gate on the owner that a plain
`cargo test` turns on: `cfg(feature = "x")` with `x` in the package's default
features, directly or through another feature, and `any`/`all` over such
gates. A feature outside that set, a missing feature table, a target the gate
leaves open, a `cfg_attr` and any gate that names `test` keep the pin
withheld, so the function a default build leaves out earns nothing.

### Format owner tails (#6578)

`format_tail_witness` in `classify/propagation_witness.rs` completes a
DirectReturn witness for a `return_value` probe whose changed expression is
the owner's whole body, one `format!("literal", args..)` tail (or a lone
`format!("literal")`, whose format may capture identifiers, `"{name}"`), on the
probe's line, matching the owner's local return-value sink. `format!`
evaluates each argument once and writes it into the `String` it returns (an
unused argument does not compile), so the changed argument reaches the
return with nothing in between, as a constant tail does. Only the bare
`format!` with parentheses, a string-literal format and arguments free of
macros, closures, blocks, branches, loops, `?`, `return`, `break`,
`continue`, `.await` and `yield`; the owner's file must hold no binding site
that may rebind `format` (a `macro_rules!`, an import, `#[macro_use]`,
`#![no_implicit_prelude]` or a foreign glob). Limit: only the owner's own
file is read, as for the standard-macro trust of owner bodies, so a
`macro_rules! format` reached from another module through `#[macro_use]`
is not seen. Whether the formatting keeps
two values apart (`{:.0}`, a lossy `Display`) is not settled here, as
integer division is not for an arithmetic tail. Without this witness
`assert_eq!(label(4), "w12")` on `fn label(x: u32) -> String { format!("w{}", x * 3) }`
read as a false `weakly_exposed` gap, because the current-path witness
refuses any macro in the path. Like a constant tail, a format tail completes
only when `owner_may_be_swapped` answers no; a `cfg` twin the related tests
may run instead leaves propagation `unknown` (#15198).

### Unchanged closures in a returned tail (#6578)

In `lines.iter().map(|l| l.cents).sum::<u64>() + 50` → `.. + 25 * 2` only
`25 * 2` changed. The closure is the same in both versions, the changed
operand of the outer `+` runs on every input, and its value reaches the
sum without passing through the closure. `ChangedSpan` in
`classify/changed_span.rs` takes the probe's paired old line, strips the
longest common prefix and suffix, parses the new line as one tail
expression and finds the smallest node covering the differing text.

1. The return-path gate (rule 3) reads a tail its whole-text check refuses
   more closely, and admits it only in one narrow shape. The changed span
   holds no closure, block, item, `&&`/`||`, assignment, or text the rule-3
   check reads as conditional. Every node from it up to and including the
   tail is an operator that evaluates all its operands (arithmetic,
   comparison or bitwise; not `&&`, `||` or an assignment), a parenthesis,
   prefix operator, cast or argument list, or a call to a named function or
   method that is not a skipping combinator and holds no closure anywhere.
   A method call whose receiver holds the change also passes when its own
   arguments hold no closure and it is not a skipping combinator, or is
   `map`: a method evaluates its receiver on every call, so
   `list.split(';').map(String::from).collect()` with only the separator
   changed is read like `list.split(';').collect()` (#19471).
   A closure beside the change in a call can discard or transform it
   (`items.iter().map(|l| ..)` with `items` changed, `fold(51, |acc, l| ..)`),
   a skipping combinator may never run it (`x.map_or(51, |v| v)`), and a
   block around it (labeled `break`, `const` item, `async`) can skip or
   rebind it, so each refuses. A call through a non-path callee
   (`(Option::map_or)(x, 51, f)`) cannot be named and refuses.
2. The current-path propagation witness, which refuses any closure text in
   the path, completes a direct return witness for a `return_value` probe
   whose whole changed expression is the owner's return-value sink on the
   probe's line when no closure encloses or sits inside the changed node,
   the changed part passes rule 1, and the expression holds no macro,
   `dyn`, `extern` or FFI name.
3. Without a paired old text, when the new line does not parse as one tail
   expression, or when the tail binds a name outside every closure (a
   `let`, `if let`, `match` arm or `for`, which can carry the change into a
   closure that may not run), both read the whole expression as before.
   When the whole changed tail is one of RIPR-SPEC-0265's admitted adaptor
   tails, that spec's rule 2 establishes the pin's adaptor gate instead:
   its keeping-pair registry tells a closure-carried change apart there,
   so this section's closure refusal does not override it (a change inside
   a `map` + `sum` closure body reads through 0265, not as a refusal
   here).

The removed old text between the same prefix and suffix must be as plain
as its replacement: a closure, block, macro, `?`, `return`, `break`,
`async`, `unsafe`, `const`, `static`, or text the rule-3 check reads as
conditional refuses, because it may have given the same value
(`(|| 51)()` → `51`). A leading `return ` and trailing `;` are dropped from
both texts; inner whitespace is kept, since it may sit in a string literal
the change touched (`"a b"` → `"a  b"`). A change
that reaches into a comment beside the tail (which parses outside it) is
read whole. Limit: a named call outside the skipping combinators can still
collapse the changed value (`max`, `clamp`, `saturating_sub`, an `as u8`
cast), as it can in a tail with no closure; this rule adds no new class of
such calls.

### Value-collapsing steps around a changed tail part (#17872)

An exact pin reads a changed tail as observed because the tail's value comes
through the changed part. A step that maps many inputs to one output breaks
that reading:

```rust
pub fn increment(current: usize) -> usize {
    from_usize(current + 1).max(Some(9)).unwrap()     // edit: current + 2
}
assert_eq!(increment(100), 9);
```

Both versions hand `max` a `None`, so the test passes on the code before and
after the change.

1. A collapsing step is a call to `max`, `min`, `clamp`, a `saturating_*`
   method, `abs`, `unsigned_abs`, `signum`, `rem_euclid`, `len`, `count`,
   `contains`, `starts_with`, `ends_with`, a comparison method (`eq`, `ne`,
   `lt`, `le`, `gt`, `ge`, `cmp`, `partial_cmp`), any `is_*` predicate, the
   function forms of the same names (`cmp::max(a, b)`), and the `%` operator.
2. When the part of the tail that differs from its old text sits inside such
   a step (as its receiver or an argument, at any depth), or the change adds
   or removes the step itself, and the both-versions fold (#8659) does not
   evaluate the owner, an `Any` return-path pin or an `unwrap_or` receiver
   pin (#17345) is refused and the finding
   keeps its observation gap. A tail that does not read as one expression is
   searched whole for a collapsing call.
3. Where the fold does evaluate both versions (`(current + 1).max(9)` on an
   integer owner), it already separates a call at which the versions differ
   from one at which they agree, and that reading stands unchanged. The same
   holds when the fold reads both payloads of a shared constructor or
   one-argument call peeled off both versions (`level(n)` to
   `level(n.min(4))`, #17347).
4. A rewrite of the whole tail (`name.len() >= 2` to `2 <= name.len()`, an
   `if`/`else` to `(hi - lo).abs()`) has no changed part inside a step and
   keeps its reading. An added or removed step (`lookup(key)` to
   `lookup(key).min(4)`) is not a whole-tail rewrite.
5. The rule applies to a changed return value. A changed `let` initializer
   or condition is a different probe and keeps its reading.
6. A change beside a collapsing step (`current.max(9) + 2`) is not inside it
   and keeps its reading. A changed line with no paired old text is not
   localized and keeps its reading.

The rule can only withhold credit. Known limits: a pinned call that does
separate the versions through a collapsing step the fold cannot evaluate
(`from_usize(current.saturating_sub(1)).unwrap()` at `increment(5)`) is also
left unconfirmed; a workspace function between the change and the tail is
still read as passing its argument on (the limit stated above); `/`, shifts
and `*` are not treated as collapsing.

### Same-named module-level functions (#6544)

A bare call used to refuse the pin whenever any other module-level `fn` of
the owner's name existed. A same-package rival no longer refuses the pin at
`establish`. Each test must instead settle its bare call on the owner through
the shared call-identity rule (RIPR-SPEC-0172, "Same-package call identity"):
`use super::celsius::snap;` pins `celsius::snap`, while a test that imports
`fahrenheit::snap`, or calls a bare `snap` that nothing in scope binds, pins
neither. A rival in another package, or one whose container is unknown,
still refuses the pin outright.

### Unwrapped `Ok`/`Some` pins (#9619)

Beside a changed `Ok(..)` or `Some(..)` tail whose other exits build only
`Err(..)` or `None` (the `Head`/`EarlyHead` exit gate), a test may compare
`owner(..).unwrap()` or `owner(..).expect("..")` with the bare value, directly
or through a local bound once from that call, as RIPR-SPEC-0225 decision 6
already allows beside a whole-value field. The comparison reads as
`assert_eq!(owner(..), Ok(value))` (`Some(value)`): a passing test cannot have
taken any other exit, because the unwrap panics on `Err`/`None`.

1. The wrapper is the changed constructor itself. A changed early
   `return Err(..)` (`Head("Err")`) takes only `unwrap_err` (#7063).
2. The owner's file must not bind the wrapper name (`Ok` or `Some`) or its
   opposite (`Err` or `None`) as a value, since the exit reasoning is by
   spelling and a rebound name could build the same payload through another
   exit, or an opposite exit that returns the pinned value would pass the
   unwrap without reaching the changed tail. The file is refused for this reading
   only, so direct `Ok(value)` pins keep their existing admission.
3. A bound local follows RIPR-SPEC-0225 rule 1: a plain name bound once by an
   immutable `let` and mentioned only by that `let` and the pinned comparison.
   A `mut` binding, a second binding, a method call or argument use, or an
   initializer around the unwrap (`.unwrap_or(..)`, `.ok()`) does not pin.
4. Every existing expected-operand gate applies to the synthesized `Ok(value)`:
   a value computed from the owner, a test helper reaching the owner, or a
   written file refuses. `assert_ne!`, a different owner and a discarded
   unwrap do not pin.

#### One-exit owners (#20377)

The same reading holds when the owner has a single exit (the `Any` exit gate)
and declares `Option<..>` or `Result<..>`: `assert_eq!(owner(..).unwrap(), 3)`
reads as `assert_eq!(owner(..), Some(3))` (`Ok(3)`), and earns exactly what
that wrapped comparison earns. The wrapper comes from the declared return
type, because a one-exit tail need not spell a constructor
(`value.checked_add(1)`).

1. The declared type must be the standard one: a workspace type named
   `Option` or `Result`, or an owner file that rebinds the name or binds the
   constructor (or its opposite) as a value, refuses, so a custom `unwrap`
   never reads as the standard one.
   A macro can give the name another meaning without spelling it where those
   scans look (`mk!(Option);` beside `macro_rules! mk { ($n:ident) => { pub
   struct $n<T>(pub T); .. } }`, or an expansion `use other::Maybe as $n;`).
   What a macro call writes is not read: following the call to its
   definitions, or asking where the name's token can come from, each left
   routes open (a wrapper, a rename, a macro handed over by name, a generated
   macro, a keyword or a path handed over as a fragment, a repetition, a glob
   import, an included file). So the reading refuses whenever a scope the
   owner sits in (the file, an inline module, a block) holds a macro call in
   item or statement position that is not a standard macro known to write no
   type (`thread_local!`, `compile_error!` and the like, written bare,
   while no workspace `macro_rules!` takes that name or defines macros, no
   workspace file spells the word `include` in code or is over the nesting
   budget and so not parsed, no `#[macro_use] extern crate`
   brings a dependency's macros in, and no import of the file binds that
   name; a qualified call such as `core::vec!` is not taken for the standard
   one, because a manifest can rename a dependency to `core`)
   (#21901). The file's imports are read again on the syntax tree, so a
   spelling the text scan misses (`use made::r#Option;`, `use{made::Option};`)
   refuses as well.

   A macro call inside another function's body, an `impl`, an `extern` block,
   a type or an expression keeps the reading, as does one in a sibling or
   nested module such as `mod tests`, whose items reach the owner only
   through an import. Not read: an attribute or derive macro, and a macro
   call in another file whose items the owner's file imports by
   `use super::*;`. Accepted lost credit: an owner beside a macro call that
   in fact writes no such item.
2. The comparison keeps the call text it was written with, so the
   same-value fold of #8659 still reads the call's arguments through
   `.unwrap()` and `.expect("..")`: `assert_eq!(scale(0).unwrap(), 0)` beside
   `n * 2` to `n * 3` stays uncredited, as `assert_eq!(scale(0), Some(0))`
   does.
3. Every gate of the wrapped comparison applies unchanged, including a pinned
   value neither version returns and a computed expectation.

#### A constructor tail below early-return guards (#20528)

The same-value fold of #8659 peels one shared constructor off both versions
(`Some(n * 2)` to `Some(n * 3)`) and compares the payloads at the pinned
input. It reads the same tail below early-return guards:

```rust
pub fn bump(n: i32) -> Option<i32> {
    if n > 100 { return None; }
    Some(n * 2)          // changed to Some(n * 3)
}
```

`assert_eq!(bump(0), Some(0))` and `assert_eq!(bump(0).unwrap(), 0)` pass on
both versions, so neither earns `exposed`; `bump(2)` separates the versions
and keeps it.

1. Every statement above the tail must be `if <condition> { return <value>; }`
   with no `else`, and the guards must be the same text in both versions.
   The reading excludes recognized self calls (#22612). At a pin, both versions
   therefore take the same early exit or both reach the tail. Equal payloads
   at that call suffice for agreement whichever path they take.
2. The reading only withholds credit. Different payloads say nothing, because
   a guard may return first; a pin on the guard's own value keeps the reading
   it had.
3. A `mut` in the parameter list, or a condition holding a block, macro,
   closure, assignment, `let` or `.await`, refuses: the condition could
   change what the tail reads. The owner then keeps its earlier reading.

#### A difference below a guard needs a reachable input (#22612)

For a direct pin or a forwarding wrapper (#20135), the bounded search for
a difference must find an input at which every shared guard folds to false
and the two payloads differ. The search includes literals from the guard
conditions and tries the negative neighbour of zero for sign checks within
the existing limits. An early return or an unreadable condition rules out
that input as a witness. Direct comparisons of integer parameters and
signed or unsigned literals use each parameter's declared width.
Arithmetic in guards needs the existing shared-width checks for boolean
payloads.

With `if n != 0 { return None; }`, only zero reaches the products above.
Both return `Some(0)`, so the same-value rule leaves the earlier reading
alone. With `if n != 0 && n != 47 { return None; }`, the products differ at
47 and a pin at zero reads `weakly_exposed`. Failure to find a witness on
the grid never establishes equivalence for all inputs.

The guarded peel refuses a call of the owner by name in either version,
even when a forwarding wrapper supplies the arguments. This includes
qualified and raw names. A possible self call through a renamed import
in the owner's scope or a same-file constant initialized with a path
ending in the owner's name also rules out the guarded peel. General
indirect call resolution is outside this reading. With
`if n <= 1 { return Some(n); }` followed by `bump(n - 2)` changed to
`bump(n / 2)`, both versions call `bump(2)` at four. That inner call
returns `Some(0)` before and `Some(1)` after, so a pin on `Some(1)` keeps
its credit. A guard that returns a self call can likewise return different
values despite identical text. The separate integer recursion fold (#20229)
can still compare whole return values where supported.

### Claims payload pins (#9619)

claims' `assert_ok!(call)` and `assert_some!(call)` evaluate `call` once, panic
unless it has the named variant, and yield the payload, so
`let q = assert_ok!(owner(..)); assert_eq!(q, literal)` reads as the unwrapped
`Ok`/`Some` pin above (`let q = owner(..).unwrap();`).

1. Trusted import. `assert_ok`, `assert_err`, `assert_some` and `assert_none`
   are trusted test-scoped macros (like `expect!`): trusted only through a
   `use claims::{..}` import under their own name that the test's file carries
   and whose `claims` package is a plain registry requirement on the same
   manifest terms as `pretty_assertions` (Required Evidence below). A rename,
   another crate's import, a local `macro_rules!`, a `path`, `git` or
   `package` dependency or a missing dependency leaves the macro opaque, as
   any unknown macro is.
2. The owner call. An owner call inside a verified claims macro binds nothing,
   so it does not trip the bare-call rebinding refusal that other macros'
   arguments do.
3. The payload. Only `assert_ok!`/`assert_some!` holding exactly the owner call
   as their whole operand read as the unwrap; `assert_some!(call.ok())`, an
   operand with anything around the call, and `assert_err!`/`assert_none!`
   (which yield the other side) pin nothing. The binding, expected value and
   exit-gate rules are the unwrapped pin's.
4. Direction. The macro must match the pin's wrapper: `assert_ok!` reads only
   an `Ok` pin and `assert_some!` only a `Some` pin. A pin on the `Err` exit
   (`ErrVariant`, or a field gate wrapped in `Err`) is the opposite direction,
   since the macro panics on that exit before any comparison.

Import scope (#12462): a `use` names its macro in its own module and in the
test's own body, and a child module does not inherit it. So the claims import
counts when it is in the test's own module, directly in the test's body, or in
an ancestor module and every module between that ancestor and the test
re-imports it with `use super::*;` or `use super::name;`. An import in another
function, in a sibling module, in a nested block of the body, or in an
ancestor whose child modules do not re-import it does not count. An import or
re-import under any `cfg` or `cfg_attr` other than the plain `#[cfg(test)]`
counts as compiled out, even when its predicate might be true: a gate that is
not provably on is not credit. A doc example has no test span in its own
source, so only its root-level imports count, and a span that places no test
function credits nothing. The test side's binding scan reads the manifest
verdict and shadowing as before.

Accepted limitation: only `use super::*;` and `use super::name;` are read as
re-imports. A re-import by another spelling (`use super::{assert_ok};`,
`use crate::..`) leaves the macro unproven, which loses credit and never adds
it. `expect!`'s import keeps its file-granular read.

### Claims payload equality pins (#12304)

claims' `assert_ok_eq!(call, expected)` and `assert_some_eq!(call, expected)`
evaluate `call` once, panic unless it has the named variant and compare the
payload with `expected`, so each reads as the unwrapped pin above
(`assert_eq!(call.unwrap(), expected)` beside an `Ok`/`Some` tail).

1. Trusted import. `assert_ok_eq` and `assert_some_eq` join the trusted
   test-scoped claims macros of "Claims payload pins" rule 1 and are trusted
   on exactly that terms: a `use claims::{..}` import under their own name
   that the test's file carries, whose `claims` package is a plain registry
   requirement on the same manifest terms as `pretty_assertions`. A rename,
   another crate's import, a path-qualified invocation, a local
   `macro_rules!`, a `path`, `git` or `package` dependency, a missing
   dependency or no import at all leaves the macro opaque. Without verified
   import evidence the macro earns no credit and no grade.
2. Shape. One plain invocation whose first operand is exactly the owner call
   and whose second operand is a literal (`4`, `-1.5`, `'x'`, `true`,
   `"text"`, `String::from("text")`), or, for a whole-value field pin
   (RIPR-SPEC-0225), the struct literal of the owner's type that gate reads
   (`assert_ok_eq!(config(2), Config { retries: 3 })` beside an
   `Ok(Config { .. })` tail). Further arguments are the panic
   message and decide nothing. An owner call in the second operand, a
   non-literal expected operand (a binding, a constant, a call, a value
   computed from the owner) and an owner call wrapped in anything refuse.
3. The pin. The binding, expected-value and exit-gate rules are the unwrapped
   pin's, applied to the synthesized `Ok(expected)` / `Some(expected)`.
4. Direction. `assert_ok_eq!` reads only an `Ok` pin and `assert_some_eq!`
   only a `Some` pin; a pin on the `Err` exit, or `assert_ok_eq!` on a
   `Some` tail, is the opposite direction, since the macro panics on that
   exit before any comparison. An owner file that binds `Ok`, `Err`, `Some`
   or `None` as a value refuses, as for the unwrapped pin.
5. Grade. The oracle extractor stays text-only and reads the line
   `unknown` / none (RIPR-SPEC-0120). Reveal grades it `exact_value` /
   strong for one probe, and only for the `return_value` family and the
   whole-value field pin of the `field_construction` family (#12394 item 5),
   when this pin admits the assertion (RIPR-SPEC-0231 rule 10). The grade lives in the
   finding's related test. Analyses that read the extracted oracle list
   directly (test-grip evidence, the refusal notes) still see no oracle on
   that line.

The import is read at file granularity, with the same accepted limitation as
"Claims payload pins".

### Pinned literal neither owner version returns (#12716)

An owner-return pin compares the owner's call with a literal. A literal equal
to the value the owner returned before the diff, or to the value it returns
after, tells the versions apart: the test passes on one and fails on the other.
A literal that neither version returns fails on both, so it cannot notice the
change.

1. Closed subset. The owner, before and after the changed line, is a bare-name
   `fn` whose parameters are plain `ident: <one integer type>`, whose body is
   only `if COND { return RET; }` guards and a tail, and whose integers are
   decimal literals and parameters joined by `+ - * / %`, unary `-` and
   parentheses, in `Ok(..)`, `Some(..)`, `Err(..)`, `None` or bare. Every
   intermediate value is checked in the parameter type; an overflow or division
   by zero is not evaluable. The old version is the owner with the changed line
   replaced by the diff's old text when that line is the owner's only changed
   line, and otherwise the owner rebuilt as #19562 below says; a diff with no old
   line is not evaluable.
2. The call. Its arguments are plain decimal literals (optionally negated) and
   it is spelled exactly as the owner call: single-line or multi-line, bare, or
   followed by `.unwrap()` when the pin unwraps.
3. Withhold. When both versions, run on those arguments, return a bare
   integer `a`, `Ok(a)` or `Some(a)` and the pin names the same shape with
   another integer, or take an `Err(..)` or `None` exit that the pin names as
   `Ok(..)` or `Some(..)`, or return `Ok(a)` where the pin names `Err(..)` or
   `Some(a)` where it names `None` (#19590), the pin does not credit. This applies to `assert_eq!`, `matches!` and the
   claims `assert_ok_eq!` / `assert_some_eq!` alike.
4. Whole-value field pins (#12394 item 5). For a RIPR-SPEC-0225 whole-value
   field pin the same question is asked of the changed field alone: the text
   after `field:` on the changed line (the diff's old text for the old
   version) is read as an integer expression over the owner's parameters, in
   the field's declared integer type, which must match the parameters' type.
   Straight-line `let name = expr;` bindings above the field are substituted
   into it (`let n = n + 1;` above `retries: n + 1` reads as `(n + 1) + 1`); a
   guard, a mutation, a `mut` or typed binding, or a binding inside the
   literal leaves the owner unread. When the pinned struct literal gives the field a decimal integer that
   neither version computes for the call's literal arguments, the pin does not
   credit; the other fields of the literal are not read. This applies to
   `assert_eq!` and the claims `assert_ok_eq!` / `assert_some_eq!` alike.
   Both-version arithmetic panics (#19571). A zero divisor, and the signed
   minimum of a fixed-width parameter type divided by `-1` (`/` or `%`),
   panic in Rust under every overflow-check setting. A call no version
   returns from is not evaluable as a value: `i32::MIN % -1` is not `0`.
   When both versions stop on the same one of those four panics for the
   call's arguments, with `&&` and `||` skipping their right side as Rust
   does, the test has one outcome on either version and the pin does not
   credit, whatever literal it names. An admitted pin sits in a test
   without `should_panic`, where any panic fails it, so a version that stops
   on one of those panics also counts as not returning the pin: a pin that
   neither version returns does not credit when one version panics, or both
   panic differently (#19591 review). The pin of the value the returning
   version computes still credits. The overflow rule below covers an overflow
   that panics only with overflow checks on; the 32-bit minimum of an `isize` owner (not that
   type's minimum on a 64-bit target), keeps its current result.
   Overflowing arithmetic (#19611). An operation that leaves the declared
   type's range panics under the default test profile and wraps in a release
   build. When either version's arithmetic leaves the range for the call's
   arguments, the pin does not credit unless it equals one version's
   release-build (wrapped) result, an in-range result counting as its own: a
   pin neither version returns fails on both in every profile. The wrapped
   value stays credited, since it tells the versions apart under
   `--release`. The wrap is read only at the parameters' type, so an owner
   whose signature returns another type (`fn f(a: u8) -> u32`, or a
   `Result` / `Option` payload), an operation with no parameter under it,
   a `u128` or 128-bit owner, a pointer-sized owner (`isize` / `usize`, read
   here with a 32-bit range) and a call either version cannot be read for
   keep their current result. This only withholds credit.
5. Fail open to today's reading. A call or owner outside the subset, an
   `Err(..)` payload, a wrapper mismatch the compiler would reject and every
   pin either version agrees with keep their current result.
6. Tuple-struct owners and operands both versions agree on (#12808). When the
   changed tail is the whole `T(e)` / `Self(e)` of a one-field built-in
   integer tuple struct, the owner is lowered to the same subset (every `T`
   or `Self` parameter and `self` becomes the field's integer, `p.0` becomes
   `p`, the constructor is dropped; a parameter named `self_` or a repeated
   name is not lowered) and the call must pass only `T(<decimal literal>)`
   operands, receiver first. When both versions return the same value for
   those operands, and differ for some operand vector drawn from `1, 2, 3, 5,
   -2`, no assertion on that call can tell the change apart and the pin does
   not credit. A rewrite equal on every probed vector (`a + b` to `b + a`)
   and anything outside the subset keep their current result. This is a
   bounded static check, not a proof of equivalence. The neither-version
   check of item 3 applies to the same lowered call (#19592): when the pin is
   a plain decimal integer, bare behind a `.0` projection or inside the
   struct's own constructor (`T(99)`), and both versions return another
   integer for those operands, the pin does not credit. The constructor form
   compares with the struct's `==`, so it is read only when that is the
   derived `PartialEq` (one declaration, no hand-written impl) and the
   call is not read through `.0`. A bare
   integer compared with the whole struct, not its `.0`, runs through a
   `PartialEq<integer>` impl and keeps its current result, as does a
   computed, bound or suffixed pinned value. A float literal such as `15.0`
   is not a `.0` projection. The rule covers the owners
   rule 6 lowers.
   Known limit (#19599): the finding still reads `exposed` when the pinned
   value neither version returns is spelled `T(0_99)`, `T((99))`, `T(99i64)`
   or `crate::T(99)`, or is bound by a `let` or `const` first. It also does
   for the plain `T(99)` of a free-function owner whose test sits in the same
   file. Such a test fails on both versions, so a suite that passes does not
   contain it.
   The `.0` projection of such an owner's call (`owner(..).0`, or `r.0` for
   a `let r = owner(..);` binding) is read through the same gates whether it
   is spelled `assert_eq!(owner(..).0, v)` or as the lone top-level `==` of
   one plain `assert!(owner(..).0 == v)` / `assert!(v == owner(..).0)` (a
   trailing message argument is allowed; #19608). The `assert!` form hands
   the pin evaluation the two operands its `assert_eq!` twin is handed, so
   every refusal above applies unchanged and no new evaluator exists. `&&`,
   `||`, `!`, `!=`, ordering comparisons, `matches!`, `debug_assert!` and an
   Err-return guard twin keep their earlier reading.
   An owner written on one line
   (`fn plus(a: T, b: T) -> T { T(a.0 + b.0) }`) reads as the same owner
   with its tail on its own line does (#19599).
   The agreeing-operand rule also withholds the shared constructor name for operator syntax
   (`T(2) + T(2)` for an `Add` owner), a `matches!` pattern, a bound result
   and operands bound once to a literal (#19602). Operator syntax only
   withholds here: it is never read as a pin of its own.

### A bare-call pin reads the diff's old owner (#19562)

The old owner is the diff's old owner (#19562, sibling of #19190). Pairing
the changed line's old text with the rest of the new owner is the old
owner only when that line is the owner's sole change. When the diff also
changes another line of the owner (a guard's condition beside the tail),
the mixture is neither version: `if a > 5 { return Err(1); } Ok(a + 1)` to
`if a > 20 { return Err(1); } Ok(a - 1)`, called as `owner(9)`, returns
`Err(1)` before and `Ok(8)` after, but the old tail read through the new
guard is `Ok(10)`, so a pin of `Ok(10)`, which fails on both versions, read
`exposed`, and the mirror edit (old `Ok(10)`, new `Err(1)`) refused the pin
of the old value `Ok(10)` that does notice the change. The old owner is
rebuilt by putting every added line of the owner back to the removed line
it positionally replaces. When the diff does not show the whole old owner
(an added or removed line with no replacement, including an added or
removed comment or blank line inside the owner, a paired old line outside
the owner, a removed owner line left unpaired, or an old owner the subset
does not read; a removed line the diff places at the owner's first line
with nothing paired, such as a doc comment deleted above an unchanged
signature, is not an owner line and is not counted) the new owner alone answers: a pin
of a value it provably does not return is refused, and a pin of the value it
returns keeps its credit. A pin of the old value is refused there too. The
single-changed-line reading is unchanged, and the guard-return pin
(#14387) already refuses an owner with another changed line.

### Bool-owner pins

An owner whose signature declares `-> bool` has two values, so a bare
`assert!(owner(..))` pins its whole return value to `true` and
`assert!(!owner(..))` to `false`, exactly as `assert_eq!(owner(..), true)`
would. Such an assertion is a pin when:

1. The owner declares `-> bool` (the signature text, not inference).
2. The assertion is one plain, unqualified `assert!` (never
   `debug_assert!` or a path-qualified macro) whose condition, the first
   argument, is a complete call of the owner with nothing chained after it,
   optionally negated by one `!`. A conjunction, a comparison, a chained
   call or a double negation pins nothing about the owner's result. Message
   arguments do not decide whether the test fails and are not read.
   The receiver may be a value written in place (`V { .. }.f()`, `V(..).f()`),
   typed as the same text bound by a `let` would be. Its own text may hold
   dots (`V { name: "".to_string() }.f()`, `..Default::default()`), which are
   not the method call's (#21996). A receiver that holds a dot and calls a
   function of the owner's name as `name(` refuses, and so does one in
   parentheses.
3. (#9074) The condition may instead be one plain identifier (optionally negated by
   one `!`) that the test binds once with an immutable `let` to a complete
   owner call, read under the same binding rules as `assert_eq!(binding, true)`
   (RIPR-SPEC-0225 rule 1): the binding is a scalar used only as a whole
   operand of assertions after the `let`, and it is the whole condition of
   this assertion. A mention in this assertion's message arguments
   (`assert!(hit, "{}", hit)`) is not counted (#14158): they are formatted
   only after the condition has failed. A `mut` or reassigned binding, a
   disjunction (`assert!(hit || other)`), a copy or other non-assertion
   use, or a binding named only in the message refuses.
4. Every other rule above holds unchanged: execution and macro admission
   (the parser collects `assert!` invocations alongside `assert_eq!`), call
   identity and binding defeats, `#[should_panic]`, and the return-path
   gate. A bool owner with an early `return` has no `Ok`/`Some` head, so the
   gate refuses it.

The pin observes two probe families:

- `return_value`: the changed tail, as for `assert_eq!`.
- `predicate`: only when the predicate is the bool owner's whole tail (the
  return-path gate matches it), so the predicate's value is the owner's
  return value. A predicate inside a branch, or one operand of `&&`, never
  pins.

The assertion's `oracle_kind` stays the classifier's `relational_check`
(RIPR-SPEC-0231 keeps `classify_assertion` the single kind authority). Only
its strength relative to the probe rises to strong, the same probe-relative
adjustment `probe_relative_oracle_strength` already makes per family.
One reading changes kind first (#20447): the classifier reads `.unwrap(`,
`.expect(` or a side check anywhere in the condition as `smoke_only`, also
where it only builds an input, as in
`assert!(Version::parse("1.0.0-a").unwrap().is_prerelease())` and
`assert!(large("11".parse().unwrap()))`. Where this pin admits such an
assertion, the condition is the owner's bool result, so for that probe alone it
is read as `relational_check` / weak and then raised like any other bool pin,
and boundary pairing reads it the same way.
An assertion the pin refuses keeps `smoke_only`: a condition joined by `&&` or
`||`, an owner call inside another call, a closure or a message argument, and
`assert!(owner(..).unwrap())` on an `Option<bool>` owner, which is sound but
read only as `assert_eq!(owner(..).unwrap(), true)` today.
Predicate boundary pairing reads the same pin decision, with the same
foreign-import and cross-package defeats reveal applies, so `exposed` still
needs one test that feeds the boundary input and pins that call's result.
`assert!(gate(50))` alone stays `weakly_exposed` for a change at 10.

Pairing reads only the asserted operands. A boundary call or a binding of
one that appears in a message argument (`assert!(gate(50), "{got}")`) is
formatted, not checked, and never pairs. The line-level activation
fallback applies only when the assertion's operands hold the line's sole
owner call, so `let got = gate(10); assert!(gate(50));` on one line does
not pair either. An owner call or binding spelled only inside a comment or
string literal is not a call or a reference. These rules hold for
`assert_eq!` as well.

#### Repo repair boundary evidence (#8610)

The repo-seam producer also consumes this pin for a `predicate_boundary`
that is the boolean owner's whole tail. Both full and compact evidence,
related-test ranking and repair receipts use the same admitted strength;
the extracted `relational_check` / weak fact remains unchanged.

This first repo slice admits direct bare owner calls with literal integer
arguments. The owner must declare `-> bool`, its parameters must be known
fixed-width primitive integers, and its statement-free tail must compare
only those parameters and integer literals. The existing evaluator must
complete and agree with the assertion's true or false expectation. An
unknown or contradicted fold supplies no new credit. Arithmetic, casts,
overloaded operands, pointer-sized types, earlier statements, qualified
calls and let-bound results retain their prior reading in this slice.

Owner and assertion execution admission still run through `OwnerReturnPin`.
The existing boundary-pairing authority must pair the selected assertion
with the same test's exact boundary call, using that test's actual
activation facts and preserving its complete assertion set. An unasserted
`is_adult(18)` beside `assert!(is_adult(30))`, an early-return mask, a
deciding disjunction or an assertion on another owner cannot borrow this
credit. Static movement remains independent of focused test execution.

The same owner's `return_value` seam over that whole boolean tail consumes
the identical admission (#11111): it observes the same returned value, and
the diff-mode return-value finding already credits the pinned assertion,
so `ripr check` and `ripr repair` read one verdict for the change. Every
gate above applies unchanged; a return-value seam whose owner tail is not
the admitted comparison gains nothing.

### Lone-equality pins

`assert!(owner(..) == v)` fails exactly when `assert_eq!(owner(..), v)`
does, and a terminal Err-return guard `if owner(..) != v { return Err(..) }`
in a test returning `Result` is its assertion twin `assert!(owner(..) == v)`
(RIPR-SPEC-0154). The pin reads the two operands of such an equality as it
reads `assert_eq!` operands when:

1. The assertion is one plain, unqualified `assert!`, or a terminal
   Err-return guard whose twin RIPR-SPEC-0154 establishes.
2. The condition holds exactly one top-level `==`: outside parentheses,
   brackets, braces, comments and strings. A top-level `!=`, `<`, `>`,
   `<=`, `>=`, `&&`, `||`, `=`, closure pipe or second `==` refuses, as
   does a negated condition (`!(a == b)`, and a guard `if !a == b`, which
   is `(!a) == b`). An `==` guard's twin is an inequality and pins nothing.
3. Every other rule above holds unchanged: one side is the owner call shape
   and the expected side does not name the owner, the self-computed
   expected check (RIPR-SPEC-0035) reads the same operands, execution and
   macro admission (the parser keys each terminal Err-return guard by its
   `if` line and whitespace-free condition, with the same eager-path
   gates), `#[should_panic]`, the test's line range and the return-path
   gate. The #6974 let-bound result rule reads a plain `assert!` here as
   it reads `assert_eq!` (#14085): `let v = owner(..); assert!(v == 4);`
   fails exactly when `assert_eq!(v, 4)` does, so `v` is the call when one
   side of the single `==` is the binding alone, the condition names it
   nowhere else, and every #6974 binding condition holds. A guard twin
   over a binding (`let v = owner(..); if v != 4 { return Err(..) }`)
   stays unpinned.
4. A guard reads only its condition. A macro inside its body runs only
   when the guard fires, so it is never the pinned assertion, and the
   self-computed check selects its reader the same way: an `assert_eq!`
   spelled in a message, comment or guard body does not switch it.
5. The guard's `return Err(..)` must be the prelude variant, not a shadow:
   a test file that binds the value name `Err` anywhere (a `fn`, `const`,
   `static` or struct constructor of the name, a pattern binding or
   parameter, an import of the name or into the name, or a glob import the
   file cannot see through) refuses every guard twin in the file. A glob
   rooted at `super` inside an inline module or at `self` re-imports only
   the file-local definitions the whole-file scan already refuses, so the
   idiomatic `use super::*;` test module neither shadows nor withholds;
   every other glob (`crate::..::*`, an external crate, a path that may
   leave the file) stays opaque and refuses. A shadowed `Err` can return
   `Ok` on the changed behavior, so the guard passes exactly when it must
   not (`fixtures/owner_return_pin_err_guard_shadowed_err`). The refusal
   is file-wide and spells the whole name: coarser, and conservative — it
   withholds credit, never mis-credits.

Refused, conservatively: a guard with an `else` branch; `if !(a == b)`;
a parenthesised `(a == b)`; a condition split across lines; a guard
inside a closure, nested `fn` or async block, whose `return` leaves only
that body; a second guard or assertion after a guard's `return`; and a
guard in a file that binds the value name `Err`.

For a changed condition no return pin is needed (#21408): there a plain
`assert!(owner(..) == v)` or its guard twin, also over a `let` bound from
that call, is graded as `assert_eq!(owner(..), v)`, under the same macro
admission and rule 5. It is graded so only when a call of that test is read and
answers the old and the new condition differently. Where the condition is not
read (`x > 0.5`, `i.abs() > 2`), the check keeps the grade of a comparison. New
code has no old version to compare with and is graded as that assertion.

### Literal `matches!` pins

`assert!(matches!(owner(..), Ok(5)))` fails exactly when
`assert_eq!(owner(..), Ok(5))` does, for the literal patterns below
(RIPR-SPEC-0231 examples 6 and 23 keep these `exact_value` / strong). The
pin reads the scrutinee as the actual side and the pattern as the expected
value when:

1. The assertion is one plain, unqualified `assert!` whose condition is
   exactly one plain, unqualified `matches!` with nothing outside it: no
   negation, no `&&`/`||`, no call wrapping it, and no other macro.
   `std::matches!` and `core::matches!` stay refused, since their roots can
   be rebound. The syntax-side macro admission lets a bare nested `matches!`
   through and binds its name like any other invoked macro, so a workspace
   `macro_rules! matches` still refuses.
2. `matches!` has the scrutinee and one pattern (a trailing comma is
   allowed, after the pattern and inside a constructor: `Some(3,)`). A
   guard (`if ..`) or a comment inside the pattern refuses.
3. The pattern is a literal value: `Some(..)`, `Ok(..)` and `Err(..)`
   around further literal patterns, `None`, `true`, `false`, numeric
   literals (optionally negated), and plain string literals. A lowercase
   `name @ literal` binding is dropped, since it matches exactly the
   literal. A wildcard, a bare binding, `ref`/`mut`, a range, an
   alternative `|`, a path (`Result::Ok`), a constant, a tuple, a slice or
   a reference refuses: each matches more than one value or names one ripr
   does not evaluate. A pattern resolves names in the test's scope, so a
   test file that binds a constructor name the pattern uses (`Some`,
   `None`, `Ok`, `Err`) as a value, or holds a glob it cannot see through,
   refuses.
4. Every other rule above holds unchanged: the scrutinee is the owner call
   shape, execution and macro admission, `#[should_panic]`, and the
   return-path gate on the normalized pattern.

### Rendered scalar pins

`assert_eq!(format!("{:?}", owner(..)), "94")` fails exactly when
`assert_eq!(owner(..), 94)` does when the owner returns a primitive scalar
(trap-shine-debug-exact-control): the std `Debug` and `Display` text of a
`bool`, `char`, float or built-in integer differs for every value but NaN,
so exact text pins the value. The pin reads the call inside `format!` as
the actual side and the string literal as the expected value when:

1. The assertion is one plain, unqualified `assert_eq!` whose only nested
   macros are plain, unqualified `format!` calls; `assert_ne!` and
   `assert!` stay refused.
2. One compared operand is `format!(template, call)` (a trailing comma is
   allowed) whose template holds exactly one `{}` or `{:?}` placeholder,
   with literal text around it: `{{` and `}}` read as braces, and `\"` and
   `\\` are the only escapes. Flags, width, precision, positional or
   named placeholders, raw strings, a second argument, or anything chained
   after `format!(..)` (`format!("{}", f(4)).len().to_string()`) refuses. The call is the owner call shape of rule 1,
   with nothing around it.
3. The other operand is a string literal whose only escapes are `\"` and
   `\\`, and whose text is the template's text before the placeholder, a
   non-empty middle, then the template's text after it. The fixed text on
   both sides fixes where the middle starts and ends, so the middle is the
   value's whole rendering. A middle of `NaN` refuses: every NaN payload of
   `f32` or `f64` renders as `NaN`, so that text pins no single value
   (#7905). `assert_eq!(format!("{{\"score\":{}}}", score(2)),
   "{\"score\":4}")` pins `score(2)` to `4`; the same template against
   `"{\"total\":4}"` refuses.
4. The owner's return type is a primitive scalar under the cell-0094 rule
   (declared `bool`, `char`, `f32`, `f64` or built-in integer, with no
   same-named item or import in the owner's file), and its return-path
   gate holds any value. Every other rule above holds unchanged.

Admitting a nested `format!` is an execution fact, shared by every
`assert_eq!` the syntax gate reads: `format!` evaluates its operands
eagerly and cannot leave the test once their tokens hold no exit, so
`assert_eq!(format!("{}", f(4)).len(), 2)` reaches the ordinary token rule
as `f(4).to_string().len()` does. Only the shape above earns the pin.

The trap twin `trap-glow-debug-nonempty` (`assert!(!format!("{:?}",
glow(2)).is_empty())`) holds for every value and stays a gap.

### Inline expect-test pins (#6578)

`expect![["text"]].assert_eq(&owner(..))` from `expect_test` compares the
actual text with the inline literal and panics on a mismatch (unless
`UPDATE_EXPECT` is set, which rewrites the expectation instead), as
`assert_eq!(owner(..), "text")` does. The pin reads the argument as the
actual side and the literal as the expected value when:

1. The assertion is one method call `assert_eq` (no turbofish) on a bare
   `expect!` invocation whose brackets hold one single-line string literal
   (`[[..]]` or `[..]`) or nothing (the empty expectation, `""`), with one
   argument. expect-test trims a multi-line literal's indentation before
   comparing, so its raw text is not the compared value and refuses. A
   single leading `&` borrows the actual value and is dropped; `&mut` or
   `&raw` refuses. The comparison is a statement or the tail of the test's
   own body; one nested in a block, branch, closure or `||` may never run
   and is not extracted as its own oracle.
2. The bare `expect!` must be expect-test's: its file imports
   `use expect_test::expect;` under its own name, verified against the
   manifest as `pretty_assertions` is (Required Evidence below), and no
   `macro_rules!`, other import or glob may bind `expect`. That trust is
   the test side's alone: `expect!` is no `std` macro, so in an owner body
   (or any binding read) it stays an unknown macro that may hide a
   `return` (a try-style `expect!(x)`), and the return paths stay open.
3. Every other rule above holds unchanged: the actual side is the owner call
   shape, execution and macro admission, `#[should_panic]`, and the
   return-path gate on the literal.

The parser grades a comparison it reads as an expect-test comparison
(`assert_eq` or `assert_debug_eq` on an `expect!`/`expect_file!` receiver)
never above `snapshot` / medium, read from its parsed shape, so a
single-bracket, spaced (`expect! [[..]]`, `.assert_eq (..)`) or line-split
call grades as the canonical spelling does. A weaker reading of the compared
value (a tautology, a broad `is_err()`) is kept.
In a file the parser rejects, the lexical fallback grades the same comparison
`snapshot` / medium only when its original statement text, joined through a
method rustfmt wraps onto the next line, parses as that method on a bracketed
`expect!`/`expect_file!` receiver outside any closure; a row wholly inside a
block comment or string literal opened on an earlier row starts no
comparison (#7878).
The oracle keeps RIPR-SPEC-0231's step-6 `snapshot` kind; as for the
bool-owner pin, only its probe-relative strength rises once the pin admits
it. `assert_debug_eq` (which compares the `Debug` text), a qualified
`expect_test::expect!` or `expect_test::expect_file!`, and every `insta`
macro stay `snapshot` / medium.

### Golden-file expect-test comparisons (#6578)

`expect_file!["path"].assert_eq(&owner(..))` pins as the inline comparison
does. `ExpectFile::assert_eq` reads the committed file (CRLF as LF; a missing
file as the empty text), compares it with the actual text, and panics on a
mismatch unless `UPDATE_EXPECT` is set, the same escape the inline form has.
The rules above apply with four differences:

1. The macro's one argument is a single string literal naming the file. A
   computed path (`concat!(..)`, a binding) or the inline form's double
   brackets refuses. `expect_file!` resolves the path against the test
   source's directory, so the literal must be relative and stay in the
   tree: an absolute path (`/tmp/x`, a drive-letter path, `\\host\x`), a `~` path or
   any `..` segment may name text the commit does not fix, and refuses. A
   non-raw literal with any escape (`"\u{2e}\u{2e}/x"`) refuses too, since
   its decoded segments are not the source text.
2. The bare `expect_file!` must be expect-test's under rule 2: its file
   imports `use expect_test::expect_file;` (alone or grouped) under its own
   name, verified against the manifest, and nothing else binds
   `expect_file`. In an owner body it stays an unknown macro.
3. The file is never read. The pin needs only that the compared text is
   fixed by the commit; its content does not decide whether a changed
   return fails. So the expected side is a stand-in that only a return-path
   gate admitting any value of the owner's type accepts; a gate that checks
   the expected value (an exact bool, a constructor head, a whole-value
   field literal) refuses it.
4. The test must not be able to write the file first. A test body that
   writes, creates, copies or renames a file (`fs::write`, a bare `write(..)`
   under `use std::fs::write`, `File::create`, `OpenOptions`, `fs::copy`,
   `fs::rename`, any path-qualified `write(..)` or `create(..)` such as
   `<File>::create` or `fs_err::write`), runs a `Command`, makes a symlink,
   persists a temp file, or calls `set_var` / names `UPDATE_EXPECT`, lends no
   golden-file pin, and neither does a test whose file renames an import
   from `std::fs` or `std::env` (`use std::fs::write as save;`), which would
   hide the write behind another name: it could derive the golden from the owner and compare
   the owner with itself. Read from the test's masked body text, so it also
   refuses a test that writes some unrelated file; a write hidden in a
   helper the test calls is not seen (#8097 tracks the same hole for
   `assert_eq!` against a file read back).

Rejected: reading the golden file into the expected literal. The seam cache
keys on Rust sources, so a golden edit would not invalidate the reading, and
no gate the stand-in passes depends on the text. Rejected: keeping
`expect_file!` at `snapshot` / medium. It compares the whole value exactly,
as the inline form does; the corpus row
`lib-expect-test-expect-file-golden` kills both mutants at runtime.

### Tail `if`/`else` branch values (#14385)

When the owner's tail is an `if`/`else`, each branch block's tail value is
what the owner returns, so it gets a `return_value` probe like a plain tail
(and an `error_path` probe when it builds an error). `else if` chains and
nested `if` branch tails recurse. Exclusions:

- a branch tail that is itself `if`, `match` or a loop gets no shape, decided
  by AST kind (so `if` or `match` alone on its line is still excluded);
- a value on any line of its `if`'s condition gets no shape, because an inline
  branch already flows to the return through that line's predicate (#7626);
- a branch value that is a comparison or boolean expression
  (`input.len() > 3`, also inside parentheses or under `!`) keeps only its
  predicate probe, so a weaker second row
  cannot turn a discriminated predicate into a gap (verdict corpus
  `spec-b-0159-recursive-helper`);
- an `if` without `else` is a statement, not the owner's value.

This adds probes only; it does not widen Rule 3. A pin of the owner's result
still credits a branch value only weakly, as for an early return (#14387).

### Short-circuit tails (#7969)

Rule 3 refuses `&&`/`||` because a pin may never evaluate the changed
part: `x == 0 && 0 == y` pinned only at `both_zero(1, 0)` returns `false`
from `x == 0`, and the changed `0 == y` never runs. One shape is admitted,
and only per pinned call:

1. The owner has plain identifier parameters (no receiver, no pattern, no
   generics), no `?`, no other `return` and no statement before the
   tail (`let x = x + 1;` would make the call's arguments differ from the
   values the chain reads), and its whole body is one
   chain joined only by `&&` or only by `||` (a mix needs precedence and
   refuses). Each operand is a `bool` parameter after any number of `!`,
   or one comparison (`==`, `!=`, `<`, `<=`, `>`, `>=`) of two atoms, not
   both literals, with no leading `!` (`!x == 0` is `(!x) == 0`). An atom
   is a parameter, a plain integer or `bool` literal, an unescaped char
   literal, a parameter `%` or `/` a nonzero integer literal, or (#15030)
   an escape-free string literal (`"--verbose"`; no `\` or inner `"`, not raw
   or byte). A comparison with a string literal reads only when its
   parameter is declared `&str`, `&'a str`, `String` or `&String`, whose
   `==` compares text. A newtype may implement `PartialEq<&str>` its own
   way, so it refuses the whole chain. Such an
   operand cannot call, index, overflow, divide by a variable or write, so
   skipping it changes only the value. Anything else (a call, field,
   index, cast, parenthesis, macro, constant, float, `+`/`-`/`*`) refuses.
2. The pinned call evaluates every operand on some run. ripr reads each
   argument on each run: a plain literal, a column of a constant-row `for`
   table in the test (RIPR-SPEC-0186) whose loop body holds the call (or of a
   constant-row `[..].iter().for_each(|row| ..)` table, or of the literal
   call rows of a bound closure, example 10), or, for an assertion borrowed from a
   check helper (rule 7), the helper's parameter at each of the test's
   eager calls. On at least one run every operand but the last must take
   the value that does not short-circuit (`true` for `&&`, `false` for
   `||`). A run with any argument ripr cannot read, the last operand's
   included, never counts.
3. Every other rule holds unchanged. The predicate twin pins through the
   same gate, as for any bool owner's whole tail.
4. Propagation (#8037). An admitted chain that is the owner's whole body
   completes a DirectReturn witness on its line (limitation
   `short_circuit_owner_tail`), as a constant tail and an admitted
   iterator-adaptor tail (RIPR-SPEC-0265 rule 3) do: its operands are
   comparisons of parameters with literals and make no calls, so its value
   is the owner's return. Before this,
   an `||` chain had no witness, because the closure-syntax guard reads any
   paired pipes as an opaque closure, so its return-value probe stayed
   `weakly_exposed` even when the pin held. Whether a pinned run evaluates
   every operand stays item 2's run check, not this edge's.

5. Dropped or added guard operands (#8361). When the changed line's old
   and new text are the same chain but for whole top-level operands that
   only one of them holds (`n != 0 && n & (n - 1) == 0` to
   `n & (n - 1) == 0`, or the reverse), `g && x` and `x` return the same
   value wherever `g` is `true`, and `g || x` and `x` wherever `g` is
   `false`. A pinned call on which, for every run, every argument reads
   (item 2's readings) and every such operand takes that value runs both
   versions to the same result, so the pin does not credit. The owner must
   declare `-> bool`, have item 1's plain parameters, and hold the changed
   tail as its whole body; the chain must use one operator, with none of
   it inside a parenthesis, bracket or brace; each operand only one version
   holds must be an item 1 operand; the operands both versions keep are
   compared as text and never read, so they may be any expression. Retained
   operands are compared as sequences of words, literals and punctuation
   runs (#15149): whitespace is layout, so `a % 2` and `a%2` match, but it
   still separates words, so `a as u8` (three words) and `aasu8` (one) do
   not; adjacent punctuation is one run whatever the spacing inside it, so
   `Vec<Vec<u8> >` and `Vec<Vec<u8>>` (and `> =` and `>=`) match, which keeps
   a layout-only edit withheld; a `.` is always punctuation, so
   `x.0.0` and `x.0 .0` match; and each literal is one entry compared
   exactly, contents included. Fail open to today's
   reading: a rewritten operand, an unreadable argument, a
   call with no run, or any shape outside this one keeps its current
   result. This is a withholding rule only and admits no new pin.

The run check reads values, not mutants: it shows the changed chain runs
to its end on a pinned input, which is what rule 3 asks of any tail.
Whether those inputs discriminate a boundary stays the infection stage's
question. In `grid-equality-table` (`day % 7 == 6 || day % 7 == 0` over a
table) the predicate keeps `infection_unknown` for computed operands; the
return value, which before item 4 lacked a complete owner-bound
propagation witness, is now credited through that witness and the pin.

### Exact projections

For an owner whose declared return type is a built-in integer under the
cell-0094 primitive-scalar check, `assert_eq!` on these projections of the
owner call against a plain decimal literal `e` pins the call
(trap-ceiling-wide-min-control, trap-muffle-times-one-control):

1. `call.min(k)` with `e < k`: a result below the bound is the call's own
   value, and any other value yields either itself or `k`, both unlike `e`.
2. `call.max(k)` with `e > k`, symmetrically.
3. `call * 1`, `1 * call`, `call + 0` and `0 + call`, which keep every
   value.

`.min` and `.max` are the prelude `Ord`'s methods only while nothing
rebinds them (#7932 review). The projection refuses when the workspace
declares a `fn min` (for `.min`) or `fn max` (for `.max`), declares a
`trait Ord`, names `Ord` in a `use` item, or carries
`no_implicit_prelude`, or when the test's file globs a foreign module. A
local `trait Ord` shadows the prelude's, so `.min(k)` would resolve to it.
`* 1` and `+ 0` keep std's operator impls, which coherence fixes for a
primitive, so they do not read that scan.

`k` and `e` are plain decimal literals (`_` separators allowed): a
constant, a suffix, a hex literal or a negative number refuses. The call
is the owner call shape of rule 1 with nothing else around it; chained
projections, `assert_ne!` and `assert!` stay refused. The trap twins stay
gaps: `cap(2).min(1) == 1` clamps (`e == k`) and `dampen(2) * 0 == 0`
keeps no value. Residuals: a `#![no_implicit_prelude]` file whose own trait
supplies `min`, and a generic parameter named like the integer type.

For any primitive-scalar owner under the same check, `vec![call][0]`
compared by `assert_eq!` pins the call (trap-pile-first-element-control):
a one-element vector indexed at zero holds the call's own value. The
two compared operands may contain only plain, unqualified `vec!` macros.
A `format!` or `vec!` over literals used solely in the failure message does
not select a projection or supply a value pin. An opaque diagnostic may exit
during evaluation or formatting. The syntax gate still checks the message for
shadowed macros and early exits (#7953). A second element, another index, the repeat form `vec![call; n]`, anything
around the index, `assert_ne!` and `assert!` refuse. As with `format!`,
admitting a nested `vec!` is an execution fact shared by every
`assert_eq!` the syntax gate reads: the trap twin
`trap-stack-container-length` (`assert_eq!(vec![stack(2)].len(), 1)`) now
reaches the ordinary token rule and reads `weakly_exposed`, still a gap.

Input separation (#18860). Each derived pin above (`vec![call][0]`, the
`format!` rendering of the call, and the exact integer
projection) holds the call's own value, so it separates the two versions
exactly where the bare call does. It is read through the same bare-call fold:
a literal call at which the old and new owner fold to the same value
(`vec![weight(0)][0] == 0` under `input * 2` and `input * 3`) passes on both
versions and refuses, as `assert_eq!(weight(0), 0)` does; a separating input
(`vec![weight(4)][0] == 12`) keeps the pin. A call whose arguments are not
literals the fold reads, or an owner it cannot fold, keeps the pin: the check
only withholds credit.

Discarded and nested owner calls (#19069). The same-value fold of #8659
(`change_is_invisible_to_every_assertion`) and its pin form
(`PointerReturnChange::is_invisible_at_call`) read two more shapes. Both are
withhold-only and apply to a receiver-less owner whose return type and every
parameter type is a fixed-width integer the fold enforces the range of (`u8`,
`u16`, `u32`, `u64`, `i8`, `i16`, `i32`, `i64`, written bare). An alias
(`type N = i32`), a path-qualified primitive (`std::primitive::i32`), `usize`,
`isize`, 128-bit or any other type leaves the fold on exact arithmetic, where an
overflow looks like a completed scalar, so neither shape is read and the
owner keeps its credit (a remaining false `exposed` for such owners).

- Discarded call. A top-level statement `let _ = owner(lits);`, `let _name =
  owner(lits);` with `_name` mentioned nowhere else, or `owner(lits);` holds a
  value no assertion reads. It is skipped when the call is exactly one bare or
  path-qualified owner call whose literal arguments fold to a scalar on both
  versions (an overflow or unread shape may panic on one version and keeps the
  owner mention counted). Any other second call (bound and read, passed to a
  helper, stored in a vec or struct) keeps its credit.
- Nested call. `owner(owner(0))` folds the inner call through each version's
  own body, then the outer: the reading is invisible only when both versions
  complete and agree, so `owner(owner(1))` (4 against 9) stays `exposed`. Each
  argument of a nested owner call is, after trimming, either free of the owner's
  name (a literal the fold reads) or exactly one owner call, spelled with the
  outer call's own path (`owner(owner(0))`, `crate::owner(crate::owner(0))`),
  whose closing parenthesis is the argument's last character. Any other path
  on the inner call (`dep::owner(0)`, `u32::count_zeros(0)` under an owner
  named `count_zeros`) is not resolved and may name another function, so it
  is not established and keeps the pin. Text after the inner call
  (`owner(0) + 1`, `owner(0).max(4)`, `owner(0) as i32`), a wrapper around it
  (`inc(owner(0))`), a negation or a parenthesis is not established and keeps
  the pin. The infection fold and the derived-pin fold share this rule
  (`nested_argument`). A wrapper around the whole outer call
  (`wrapper(owner(owner(0)))`) is read as transparent, as every top-level
  wrapper already is.

Float arguments are not folded (the fold is integer-only), so `owner(0.0)` is
unchanged.

### Early error-variant pins (#7063)

Rule 3 pins a changed early `return Err(..);` only when it is the body's one
`Err` exit. An owner that validates input usually has several, one per
variant (`parse_pairs` returns `MissingEquals`, `EmptyKey` and
`DuplicateKey`), so a changed `return Err(ConfigError::MissingEquals { line:
idx + 1 });` got no pin and read as a gap although
`assert_eq!(parse_pairs("host = a\nport 9000\n"), Err(ConfigError::MissingEquals
{ line: 2 }))` fails on any wrong line number or variant
(`config-missing-equals-line` in the RIPR-SPEC-0219 corpus).

1. Variant gate. When the `Err` head gate refuses, a changed early
   `return Err(Type::Variant ..);` still pins when no other exit can build
   `Type::Variant`: every other `return` and the tail are one `Ok(..)` call
   or one `Err(..)` call whose whole argument is `Type::Sibling`, optionally
   followed by one `(..)` or `{ .. }` payload that ends the argument, for a
   different `Sibling` of the same `Type`. A bare or aliased variant,
   another enum's path, an opaque `Err(e)` / `Err(f(..))`, or a sibling
   followed by more (`Err(Type::A { .. }.relabel())`) refuses, since it may
   hold the changed variant. The body has no `?` (a converted callee error
   may be any variant), no `return` sits in a closure, `async`/`const` block
   or nested `fn`, and the changed value evaluates all of its parts, as for
   the head gate. The owner's file must not bind `Ok` or `Err` as a value.
   The changed construction may instead be one arm of the owner's tail
   `if C1 { A } else if C2 { B } .. else { Z }` chain when no `return` builds
   `Type::Variant` (#15274): each arm holds only its value, no condition
   holds a block, `?` or `return`, the chain ends in a plain `else` and
   nothing follows it, and every other arm is an exit of the same kinds the
   tail may be, so the changed arm is the only source of the variant
   whichever conditions hold (`fixtures/err_else_if_arm_exact_pin`,
   `fixtures/err_else_if_final_arm_exact_pin`). A second arm of the same
   variant or an opaque `Err(f())` arm refuses, since that arm may then build
   the pinned value (`fixtures/err_tail_if_arm_same_variant_control`,
   `fixtures/err_else_if_arm_same_variant_control`,
   `fixtures/err_else_if_arm_opaque_sibling_control`).
   An exit may also be one call `receiver.map_err(|..| Type::Sibling ..)`,
   `receiver.map_err(Type::Sibling)`, `receiver.ok_or(Type::Sibling ..)` or
   `receiver.ok_or_else(|| Type::Sibling ..)` (#15274). On a standard
   `Result` or `Option` these methods return `Ok(..)` or an `Err` holding
   exactly that value, so the exit is read as `Err(Type::Sibling ..)`
   (`fixtures/err_early_return_converted_tail_exact_pin`). The receiver must
   be one by construction, because no search can show that a workspace,
   dependency or generated file defines no method of that name. It is a
   `&str` parameter followed only by calls with literal arguments of `trim`,
   `trim_start`, `trim_end`, `parse`, `find`, `rfind`, `split_once`,
   `rsplit_once`, `strip_prefix`, `strip_suffix` and, after `parse`, `ok`.
   These are inherent methods, which no trait can replace on that receiver.
   Nothing else in the owner may bind the parameter's name (`r#name` is the
   same name), hand it to a macro or declare an item, and no generic, item,
   import, glob or item macro in the scopes around the owner may take the type
   name `str`. Any other receiver, such as a helper call or a value of
   a workspace type, refuses
   (`fixtures/err_early_return_workspace_map_err_control`). The exit is parsed
   whole: a converter that builds the changed variant refuses
   (`fixtures/err_early_return_converted_same_variant_control`), and so does a
   block or conditional closure body, a converter passed by function name, a
   method after the conversion or an attribute inside it. The diff must
   leave every line of the exit alone: a conversion the diff appends removes
   no line, yet the old exit may have built the pinned error
   (`fixtures/err_early_return_appended_conversion_control`), so without the
   diff's lines the exit is not read either, nor when a line the diff adds to
   the owner holds `/*` or `*/`. Limit: declarations outside the owner are
   read only as the diff leaves them. `Type::Sibling` may have been an
   associated constant before the diff, or `str` a workspace type the diff
   removes, and neither is detected; nor is a derive or attribute macro that
   emits a type named `str`. Every exit above must read the same with its
   comments blanked.
   The gate reads only the new owner, so every error-variant pin (early
   return, tail arm or chain arm) also refuses when the diff removes lines
   of the owner other than the changed line's own old text: a removed arm or
   return may have built the pinned error at the test's input, and an
   inserted arm or changed condition may route that input to it
   (`fixtures/err_else_if_inserted_arm_control`,
   `fixtures/err_tail_if_rerouted_condition_control`,
   `fixtures/err_early_return_rerouted_condition_control`).
   When the changed line is the owner's only change, every byte that
   differs between its old and new text must sit inside the parentheses of
   one `Err(..)` call on the new line. A line holding a whole reroute, such
   as a one-line `if .. { Err(..) } else { .. }` whose condition or other
   arm also changed, refuses the pin (#17305); a payload-only edit keeps it
   (`fixtures/err_one_line_tail_if_reroute_control`,
   `fixtures/err_one_line_tail_if_payload_exact_pin`).
   For a sole scalar tuple-payload edit on a bare unary integer owner, the
   pin reads the selected branch of both owners (#17309). It withholds
   credit when the same authenticated error variant yields equal payloads
   at the asserted literal input and different payloads at another input
   on the existing unary separation grid. Both versions must select that
   same variant for each comparison. An equivalent rewrite, a condition
   that selects only the agreement input, or an unreadable computation
   supplies no such witness and keeps the existing reading. The fixture
   is `fixtures/err_selected_payload_coincident`.
   An added early `return Err(Type::Variant ..);` that no pin holds keeps the
   credit an assertion on that variant gives only while no other exit may
   build the same variant (#20273). That question reads through names the
   gate compares by spelling (#20552). An associated constant or function of
   `Type` may build each variant its value or body names, directly, through
   further associated items or through a function called by its bare name; a
   name whose declaration is not found, or that names no variant, may build
   any, and an exit through a constant of the owner's file reads as the path
   it holds (`fixtures/early_err_aliased_exit_same`,
   `fixtures/early_err_aliased_exit_other`). Such an exit does not count when
   an exact assertion on the variant passes literals that the `if` around the
   exit turns away, or for which an earlier `if` has returned, read over
   `len`, `is_empty`, `trim`, `starts_with`, `ends_with`, `contains`,
   comparisons and `!`, `&&`, `||`. The compared result, the expected value
   and the arguments are followed through the test's own bindings, a `const`
   of its file and a `for` over an array of literals; the variant counts only
   as a whole path segment of the compared value, not in a message. An owner whose last statement
   is one `panic!`, `todo!`, `unimplemented!` or `unreachable!` builds no
   `Err` there. This reading decides only whether that earlier credit stays;
   it admits no pin.
2. Owner's enum. `Type` is declared once in the workspace and every sibling
   the gate read is one of its declared variants (an associated constant
   such as `Type::NO_EQUALS` may hold any variant). The owner's file must
   not rebind `Type` through an import or alias, and must not bring any of
   its variants in by `use` (`use ConfigError::MissingEquals;`,
   `use ConfigError::*;`, `use self::ConfigError::MissingEquals as M;`),
   which would let a bare or aliased spelling build the changed variant
   unseen.
3. Payload equality. `Type` derives `PartialEq` (no hand-written
   `impl PartialEq` anywhere), and every field of every variant has no
   attribute and compares by value under RIPR-SPEC-0225 rule 4. A
   whole-value pin then compares the changed variant's payload too. The same
   rule holds a payload-carrying `Err(Type::Variant ..)` that is the body's
   one `Err` exit under rule 3's `Err` head gate, when `Type` is a
   workspace enum declaring `Variant`; an associated-function payload
   (`Err(String::from(..))`) keeps the head gate.
4. Expected value. The pinned assertion is one plain `assert_eq!` with one
   operand that is the owner call or a local bound directly from it
   (`let r = owner(..);`), compared with one `Err(..)` call whose exact
   variant is the same `Type::Variant`, written bare or after `crate::`
   (`Err(crate::ConfigError::MissingEquals { line: 2 })` qualifies; any
   other prefix, such as `external::ConfigError::MissingEquals`, may name a
   foreign enum sharing the trailing names and does not; `Err(ConfigError::EmptyKey { .. })`
   and `Ok(..)` do not). The owner call may also end in `.unwrap_err()` or
   `.expect_err("..")`, directly or in a local bound from it
   (`let e = owner(..).unwrap_err();`), compared with the bare variant
   (`assert_eq!(e, ParseError::TooLong(12))`). The test's file must not
   rebind `Type`. An equality on another function's result
   (`assert_eq!(parse_section(..), Err(ConfigError::MissingEquals { .. }))`)
   is never the pin, whatever else the test asserts on the owner.
5. Field probes. A `field_construction` probe on one field initializer of
   such a construction written on one line (`line: idx + 1` inside
   `return Err(ConfigError::MissingEquals { line: idx + 1 });`) gets the same
   pin, with one brace payload and the initializer as one of its top-level
   fields. Its `exact_error_variant` `assert_eq!` clears the missing
   field-value discriminator the way a credited clone-field pin does
   (#6692). A construction spread over several lines, or a field the line
   does not initialize, gets none.
6. Propagation. The flow producer names an error-variant sink by its
   variant alone (`Result::Err(ConfigError::MissingEquals)`), so a source
   that carries a payload never shared its identity. The witness edge is
   established, as for the call-free constructor of rule 3, when the sink
   is the error variant on the changed line itself, the changed text is one
   `Err(..)` constructor (optionally after `return`) of that exact variant,
   and any payload is call-free: no call, macro, closure, `?`, string or
   nested brace literal. A unit variant (`Err(E::V)`) has no payload and
   qualifies. A tuple payload (`Err(E::V(idx + 1))`, `Err(E::V(2, col))`)
   qualifies when its one argument list holds no parentheses, brackets,
   braces, macro, closure, `?` or string: the declared-variant condition
   below is what tells its parentheses from a call, so `Err(Wrapper::new(x))`
   (no declared variant `new`) and `Err(E::V(f(x)))` stay candidates
   (#15274). A call-free payload value that applies an operator
   (`Full(n + 1)`, `V { line: idx + 1 }`, `Full(-n)`) qualifies only when
   that value passes the integer-core evidence below, since an operand of a
   user type may route the operator through an overload that maps both
   versions to one value: `n: Count` with `type Count = Score`
   (`fixtures/err_tuple_payload_type_alias_control`) and a
   `let n = Score(n);` rebinding
   (`fixtures/err_tuple_payload_rebound_local_control`) stay candidates,
   while `n: usize` qualifies
   (`fixtures/err_tuple_payload_integer_parameter_exact_pin`). A value with
   no operator (`Full(n)`, `Full(-2)`, `V { line }`) needs no evidence
   (#17227). A one-argument tuple payload that calls also qualifies when
   the diff changes only a trailing `+ <lit>` / `- <lit>` around the same
   core (`Full(self.items.len() + 1)` to `Full(self.items.len())`), and the
   core's top level holds no operator that binds looser than `+`/`-`: the
   offset is the payload's outermost operation, so every value of the core
   moves by a nonzero constant. An offset inside a call or a method
   receiver (`(len + 1).min(9)`) stays a candidate
   (`fixtures/err_offset_payload_method_control`). The core must also be a
   primitive integer by the owner's own declarations, since an overloaded
   `+` may clamp both versions to one value: every term is an integer
   literal, a parameter declared with a primitive integer type that the body
   does not rebind, the index of a `for (idx, ..) in <p>.<src>(..).enumerate()`
   loop where `<p>` is a parameter declared with exactly one shared
   reference, `&str` (with `<src>` an inherent `str` iterator source such as
   `lines` or `chars`) or `&[T]` (with `iter`, `windows` or `chunks`), or
   one `&mut [T]` with `iter_mut`, so the inherent source is the
   parameter's own by-value method; `&&[T]` and `&mut [T]` with `iter`
   refuse (`fixtures/err_tuple_payload_double_reference_iter_control`,
   `fixtures/err_tuple_payload_mut_slice_iter_control`). The owner declares `idx` and `<p>`
   once and no macro or `use` names them
   (`fixtures/err_tuple_payload_std_enumerate_index_exact_pin`). A trait
   cannot shadow those inherent sources, and their std iterators' `enumerate`
   is `Iterator::enumerate`. Any other receiver refuses, since a trait from the
   workspace or a dependency may supply its own `iter` or `enumerate`
   (`fixtures/err_tuple_payload_workspace_enumerate_control`,
   `fixtures/err_tuple_payload_raw_identifier_enumerate_control`,
   `fixtures/err_tuple_payload_macro_enumerate_control`,
   `fixtures/err_tuple_payload_included_enumerate_control`),
   or `.len()` on such a parameter or a `self` field
   declared as a standard collection, `str` or slice, joined by
   `+ - * / %` and parentheses. A constructor or call such as
   `Score(self.items.len())` refuses whether its `Add` lives in the
   workspace (`fixtures/err_offset_payload_overloaded_add_control`), in a
   dependency (`fixtures/err_offset_payload_dependency_type_control`) or in
   an operator macro (`fixtures/err_offset_payload_operator_macro_control`).
   An integer or collection name counts only when no declaration, import,
   glob or generic parameter of the owner or its enclosing `impl`, `trait`
   or `fn` rebinds it in the owner's scope, so `fn add<Vec: Lenny>(n: &Vec)`
   refuses `n.len()`
   (`fixtures/err_offset_payload_generic_collection_control`) and
   `fn add<u32: ..>(n: u32)` refuses `n`
   (`fixtures/err_offset_payload_generic_integer_control`). An unrelated `enum Op { Add, Sub }` no longer refuses a plain core
   (`fixtures/err_offset_payload_add_variant_exact_pin`). The sign of a
   float exponent (`1e-20`) is part of its literal, and an offset whose
   negation does not fit in `i128` is refused. The variant
   path, `Type::Variant` bare or after `crate::` (no other prefix), must name, in the owner's file, a declared
   workspace enum that declares that variant, under a name no import or
   alias in that file rebinds (rule 2's owner-file condition). An import
   alias (`use crate::ConfigError as CE;`), a `type` alias, `Self::` or a
   module path names no declared enum, so its construction keeps the
   candidate witness, as before #7063.
7. Payload-only changes. A completed witness must not let a variant-only
   oracle credit a change the variant does not show. For an `error_path` or
   `return_value` probe whose changed error construction carries a payload
   (a `(..)` or `{ .. }` after the variant path) and whose old text builds
   the same variant (compared by the two trailing path segments, so
   `crate::ConfigError::V` and `ConfigError::V` are one variant), or has no
   old text (repo mode), observation is
   confirmed only by the owner pin of rules 1 to 4: an `assert_eq!` tied to
   the owner call. A written-out equality not tied to the owner call,
   `assert!(matches!(r, Err(E::V { .. })))`, `matches!(e, E::V(_))`, a
   guarded match on the variant, a RIPR-SPEC-0231 sibling exclusion
   (`assert_ne!(owner(..), Err(E::Sibling { .. }))` or
   `assert!(!matches!(owner(..), Err(E::Sibling { .. })))`), any other
   `assert_ne!` and token overlap do not confirm it. A change that replaces the variant is still confirmed by a
   variant pin (RIPR-SPEC-0107 Control B). Named residuals, each left below
   `exposed` rather than credited on a reading that can be wrong:
   - a literal-field pattern
     (`assert!(matches!(owner(..), Err(E::V { line: 2 })))`) pins only the
     fields it names, not the whole value, so it is not read as a payload
     pin for an `error_path` or `return_value` probe; the
     `field_construction` probe of a field it names keeps its own credit
     from the #6578 variant-field pattern rule, which requires a direct
     owner call as the scrutinee;
   - a variant built inside a `?` (`let v = s.ok_or(E::V(x))?;`) gets no
     early error-variant gate (the `?` is the error exit), so even
     `assert_eq!(owner(..), Err(E::V(3)))` does not confirm its payload;
   - beside those pattern pins, a `field_construction` probe is credited
     only through the owner pin of rule 5, which needs a one-line brace
     payload.

### Error exits beside a changed `return Err(..)` (#21848, #21850)

The early error-variant gate needs to know what every other exit of the owner
can build. An exit is read where it is written:

- The operand of each `?` is an exit. `Ok(..)`, one `Err(Type::Sibling ..)`,
  or a conversion to one sibling (`s.parse::<u32>().map_err(|_| E::Other)?`,
  `.ok_or(E::Other)?`, `.ok_or_else(|| E::Other)?`) cannot build the pinned
  variant. The conversion's receiver follows the rule for a converting tail
  (#15274): a `&str` parameter followed by standard inherent methods, on lines
  the diff leaves alone. Any other operand (a helper, an enum of another name
  that `From` converts, a closure with a branch) may build it, and so may a `?`
  inside a macro call, whose operand has no parse. The gate then refuses. It
  also refuses when the parameter's name is bound again anywhere in the owner,
  when the owner has a `?` and declares an item of its own (`use low::E;` can
  give the enum's name to a type that `From` converts), and when the diff
  changes the exit's lines. Where the changed return and the operand spell the
  enum differently (`E::..` beside `crate::E::..`), two enums may have the name
  and `From` may turn one into the other. The exit then counts only when the
  workspace declares one type of that name, renames nothing to it, hands the
  bare name to no macro, and its sources hold no `use` of the name, and no
  glob, that starts outside `crate`, `self`, `super` and the modules the file
  declares.
- A `return` runs to the first `;` or `,` outside brackets, or to the bracket
  that closes what it stands in, so `else { return Err(E::Other) };` and a
  one-line `match` arm read as their forms on several lines do.
- `Err(E::DEFAULT)` is spelled like a variant and may be an associated
  constant, which holds any of them. When a workspace enum of that name
  declares the pinned variant and no such variant, the exit may build the
  pinned one unless the one `const DEFAULT` in an `impl` of that name is
  written as another variant (`= E::Empty;`). A second enum of the same name
  that does declare it settles this only when no such constant exists.
  This is asked only of a function that has a `?`, or a `return` that ends at
  a bracket or a comma. In a function that leaves only by `return ..;` and its
  tail such an exit keeps its earlier reading.

So an exact pin of the new variant keeps its credit beside such an exit, and
the cases of #20273 stay below `exposed`.

Proof: `crates/ripr/tests/unit_error_variant_other_exit.rs`.

### Inserted text guards (#5305)

An inserted `if name.starts_with('-') {`, `return Err(..);`, `}` is one
behavior on three lines. The predicate has no value a test literal can equal,
so its infection stage is unknown on its own. It reads `yes` when all hold:

1. The `error_path` probe of the inserted return, classified in full, is
   `exposed`.
2. That return has an owner-return pin, so no other exit of the owner returns
   the same error.
3. That pin matched an assertion on the owner's own call. An assertion on
   another function that returns the same error does not count.

The test then ran the return, so its input made the condition true, and it
is the same-test pair the boundary reading otherwise asks for. The guard is
never read better than its return.

The three lines must all be added, with no comment on the first two, no `else`
on the closing line, and no line removed from the owner. The condition is one
`starts_with`, `ends_with`, `contains` or `is_empty` call on a plain name,
optionally negated, with one quoted string or char literal as its argument
(none for `is_empty`). A raw string, an escape or `//` in the literal, and a
returned error with a brace payload such as `E::At { p: 0 }`, are not read
here. Comparisons and `&&`/`||` chains keep their own reading, which can name
an input the tests do not try.

A test that reads the error through `matches!(owner(..), Err(E::V))` or a
wrapper that calls the owner does not match the pin, so its guard stays
`infection_unknown`.

Fixtures: `fixtures/err_early_return_converted_tail_exact_pin` (the guard reads
`exposed`) and `fixtures/err_early_return_converted_same_variant_control` (the
guard stays `infection_unknown`).

### Check-helper argument pins (RIPR-SPEC-0231 example 12)

A test-local check helper whose assertion compares two of its own
parameters (`fn assert_json_eq(actual: String, expected: String) {
assert!(actual == expected); }`) fails exactly when the two arguments the
test passes differ. At a test's eager call of a helper that rule 7 already
lends (#6482), the pin reads the helper's assertion as comparing those
arguments, in the test's own scope, when:

1. The owner's return-path gate holds any value, and the borrowed
   assertion is `assert_eq!(a, b)` or `assert!(a == b)` over two distinct
   plain parameters of the helper (a message is allowed). The helper is
   rule 7's plain check helper: its parameters are plain and never
   rebound, and it never names the owner anywhere, so neither side can be
   fed from the owner inside it.
2. The two parameters declare the same type, one of the primitive scalars
   or `String`, and no workspace item may rebind that type's name: `==` on
   two of them compares their values, while a workspace type or two
   different types may carry a `PartialEq` that ignores its operands. `&str`
   is refused: a `&W` whose `Deref` targets `str` coerces into it at the
   call, and `==` then compares only that view.
3. The test's call is an eager statement `helper(..);`, or the propagated
   whole-statement form `helper(..)?;`, with nothing else on its line and one
   argument per parameter. The propagated form is only one `?` applied
   directly to the helper call as the whole expression statement; rule 7's
   execution admission still decides whether that error propagation can reach
   the test. When the test calls the helper more than once, the first call
   that satisfies rule 4 and the owner identity and scope gates is the pin
   (an unrelated earlier `check(0, 0);`, or a call of a different function
   that shares the owner's name, does not hide a later one; the identity gate
   itself is not relaxed). Each argument is read as written, or, when it is a
   plain name, through its one `let` under
   RIPR-SPEC-0225 rule 1: bound once, never `mut`, in the test's own block,
   and used nowhere but this call. An assigned or discarded call, a qualified
   helper path, a nested or chained call, multiple statements, or any other
   shape refuses.
4. One argument is the owner call shape of rule 1, or, for a primitive
   scalar owner, a rendered template under "Rendered scalar pins" rules 2
   and 3. The other is a literal (`4`, `-1.5`, `'x'`, `true`, `"text"`) or
   `String::from("text")`, read as `"text"` while no workspace item may
   rebind `String` or `From` (a precaution: under the ordinary prelude a
   local `trait From` makes `String::from(..)` ambiguous and the test does
   not compile, but a scope without the implicit prelude could bind it to a
   conversion that calls the owner). Every test-side gate after that reads the substituted
   pair as the test's own assertion: the self-comparison, fixture and
   written-file scans, the bare-call identity and shadow checks.

So `let actual = format!("{{\"score\":{}}}", score(2)); let expected =
String::from("{\"score\":4}"); assert_json_eq(actual, expected);` pins
`score(2)` to `4`. Named residuals, each left unconfirmed rather than
credited on a reading that can be wrong: an owner call written inline as
the argument (`check(score(2), 4)`), which rule 7's eager-call lines do
not hold because the line has a second call; an argument passed by
reference (`check(&actual, "4")`); a helper over `&str`, a workspace type
or two different types; and `.to_string()` or `.into()` expected values.

### Closure-callback assertion facts (#9981)

A same-file evidence helper lends the assertions that follow its invocation of
a closure parameter to a test that passes a synchronous, call-making closure
literal at that parameter (`run_test("hi bob", || greet("bob"))`, helper body
`let got = f(); assert_eq!(got, want);`). This adds observation facts only. It
is not an owner-return pin or changed-sink discrimination: the existing
classifier still decides whether an assertion observes the changed behavior,
and an unrelated exact-value assertion can stay strong in shape while the
finding is weakly exposed with unconfirmed observation.

Admission is a small, explicit, fail-closed grammar, not general execution
analysis:

- Test side: the helper is called as a single-segment free function by a
  statement the test body reaches unconditionally and in order (`call;`, a
  tail call, or `let PAT = call;` without `else`), after only statements
  whose parsed syntax holds no `return`, `?`, `break`, `continue` or loop and
  no macro outside the trusted set (`TRUSTED_MACRO_NAMES` in `owner_pin.rs`:
  the assertion, formatting, printing, `vec!`, `matches!` and `panic!`-family
  macros and similar, none of which can `return` from the enclosing function
  on its own; not only assertion and formatting macros) and no
  closure-owned `return`, `?` or `yield` anywhere in the statement, including
  inside the callback literal itself (`|| { gate()?; true }` earns no credit;
  fail-closed, a deliberate narrowing relative to the raw early-exit scan).
  Macro arguments
  are token trees the parser does not read as expressions, so a hidden exit
  (`format!("{}", { return; x })`, `format!("{}", x?)`) is refused through the
  same trusted-macro operand escape authority the owner-pin path uses
  (`owner_pin::has_escape`), not a second token scan: it is an exit barrier
  for the current call's operands, preceding statements and tails, and for the
  helper's own prefix, before any fact is copied. Benign arguments
  (`format!("{}", x)`) do not block. The callback argument is a closure literal
  (not `async`, not boxed, not a reference) whose body makes a call that is
  not under a nested closure, `async` block or `fn`.
- Helper side: the callback parameter is an immutable plain identifier bound
  once (a `mut` binding is refused outright, which also closes parenthesized,
  destructuring and `mem::replace` reassignment, and any `&mut` borrow that
  mentions the name is refused), and invoked by a direct statement of the helper body (`f();`, tail `f()`, `let PAT = f();`)
  under the same reached-in-order rule. The helper invokes exactly one
  callback parameter, and the test reaches it with a call-making closure
  literal; a helper that invokes two or more closure parameters is not
  credited.
- Ordering: only parser-backed assertions that start after the invoking
  statement ends are copied, compared by source position (line, then byte
  column), so `let got = f(); assert_eq!(..)` on one line is credited and
  `assert_eq!(..); f()` on one line is not. On a shared line the assertion is
  identified by its parser macro site, never by text search, so a comment or
  string repeating the spelling cannot hide or move it; an assertion that does
  not map to exactly one macro site, including a repeated identical spelling,
  is refused. The callback parameter's own call is not added to the test.

The credit rides the existing same-file helper eligibility (helper role,
single definition, same module, no cfg, no `use`/nested `fn`, non-async).
Not credited by this rule: a callback forwarded to a function this rule
cannot resolve (tracing's `with_default(subscriber, fun)`, #9981's original
example; see "Forwarded closure callbacks" below), `assert_eq!(f(), x)` or
other invocations inside macro arguments, boxed or by-reference closures, and
invocations under branches, loops, or after an earlier exit.

A plain helper (one that invokes no parameter directly, so it never runs a
closure parameter or only forwards it, as tracing's `with_default(subscriber,
fun)` does) lends nothing to a test that passes it an argument containing a
call-making closure literal (#9997). The check reuses the test-side closure
grammar above, without the eager-reach and async exemptions because it only
withholds: any direct call to the helper, at any argument position and under
any branch, whose argument subtree holds a closure literal with a call or
method call in its body refuses the credit, so a bare literal, `&|| ..`,
`(|| ..)` and `Box::new(|| ..)` are all withheld; a literal only inside a nested
`fn` item in the argument is not, and a test body that does not parse refuses
credit. The withholding is per helper, not per parameter or per call: a helper
whose own assertion observes the owner directly also loses credit for a test
that hands it any call-making closure, and one such call withholds the helper
from the whole test (a missed advisory, fail-closed). Likewise a closure an
iterator or `Option` adapter runs eagerly inside the argument
(`xs.iter().map(|v| gate(*v)).count()`, `.any(..)`, `.unwrap_or_else(|| ..)`)
is withheld although the base credited it: a deliberate missed advisory.
A closure bound to a name first is withheld too (`let f = || ..; run(f)`):
the argument retains a single-segment name through parentheses, borrows or
zero-argument, nongeneric `.clone()` calls (#13219), and an earlier `let`
binds that name in a block enclosing the helper call. The initializer may be
a call-making closure literal (bare, borrowed or parenthesized), a
`Box`/`Rc`/`Arc::new` of one, or a name retained through those same wrappers.
Thus `let cloned = f.clone(); run(cloned)` and mixed alias/clone chains use
the existing binding walk. The walk follows at most four alias edges and
withholds beyond that limit, including when the terminal value is ordinary.
Each alias resolves only bindings before its own initializer; a later
call-making closure does not change an earlier clone's source.

Rebinding, `mut` and shadowing do not exempt an earlier call-making binding,
so `let f = || ..; let f = 5; run(f.clone())` is a deliberate missed advisory
instead of a guess about which binding the name reaches. A binding in a
sibling block or after the relevant use does not withhold. An established
ordinary value (`let value = gate(10); run(value.clone())`), an ordinary
computed receiver (`run(gate(10).clone())`) and a call-less closure retain
plain-helper credit. Recognizing the `.clone()` spelling only withholds:
it establishes neither `Clone` dispatch nor execution of the callback, and
does not expand the eager literal callback admission above.

The same scan still leaves these residuals: function items passed by name
(`run(make)` with `fn make() { gate(11) }`), deferred assignment, conditional
initializers, destructuring bindings, other wrapping calls or methods,
casts, and a struct field or tuple holding the closure. A qualified or
computed receiver is not a local callback binding. The scan does not model
shadowing, so a closure parameter `|f| run(1, f)` beside an outer call-making
`let f` is withheld (a missed advisory). The tracing forwarding shape is a
limitation, not a credit, until the receiving call is itself resolved (next
section).

#### Forwarded closure callbacks (#9981 forwarding residual)

A plain helper that does not invoke its closure parameter but hands it on
(`let got = with_default(fun); assert_eq!(got, want);`) is the one exception
to the plain-helper withholding above. Decision: credit only where the
receiving call is a same-file function whose own body is shown to run the
closure, one hop deep; everywhere else, withhold credit and replace the false
"has no assertion" reading with a named analyzer limit. Following arbitrary
callees, or treating forwarding as invocation, was rejected: an external
`with_default` may store, drop or conditionally run the closure, and a wrong
credit is worse than a missed one.

Forwarding grammar (`forwarded_callback_params`, fail-closed):

- the helper is not `async` and has no `self`; the forwarded parameter is the
  same immutable plain identifier, bound once, that the invocation rule
  admits, and the helper does not invoke it directly;
- the parameter's only mention in the helper body (counted by identifier
  token, so a mention inside a macro argument refuses) is a bare,
  unborrowed, unparenthesized argument of a call or method call that is a
  statement the helper reaches unconditionally and in order (`g(.., fun);`,
  tail `g(fun)`, `let PAT = g(fun);`), or the receiver of a method chain on
  such a call (`catch_unwind(fun).unwrap()`);
- every argument of every call to the helper in the test that holds a
  call-making closure, or a name bound to one (the #9997 reading), sits at
  one position, so a second closure the helper never runs cannot carry the
  owner call; the forwarded parameter at that position is the closure's, and
  the test reaches the helper call eagerly with a call-making closure literal
  there (the invocation rule's test side). Other parameters the helper
  forwards bare (tracing's `new_span(span)`, `let s = make(want);`) receive
  no call-making closure, so they are ordinary values and neither block nor
  join the rule. For this position check only, a closure whose body holds a
  macro call (`|| my_macro!(greet("bob"))`, literal or bound by `let`) also
  counts, because the macro may expand to the owner call. So
  `run_test(|| my_macro!(greet("bob")), || noop())` yields two positions and
  earns nothing; the #9997 withholding reading is unchanged.

Residual (pre-existing, not changed here): the direct-invocation rule above
reads its test side through `closure_argument_positions`, which sees only
call and method-call expressions in a closure body and does not inspect other
argument positions. A closure the helper never invokes, whose owner call sits
inside a macro, beside an invoked closure that makes some other call, can
still lend the direct helper's assertion.

Same-file forward (credited): the receiving call is a single-segment free
function defined once in the file, an evidence-helper role item of the
test's own module (the direct-helper eligibility), neither the helper nor a
name the helper binds, sharing no line with the test, whose plain body
eagerly invokes exactly one parameter, the one at the forwarded argument
position, under the invocation rule above. Then the helper's parser-backed
assertions that start after the forwarding statement ends, and the receiving
function's assertions that start after its invoking statement ends, are
copied to the test with their own lines, filtered by each function's role
(`assert_eq!` only for a `Production` integration-target item). The
receiving function's calls, except the callback parameter's own call, are
added with the helper's. A receiving function that forwards again, invokes
the parameter only conditionally, or otherwise does not eagerly invoke it is
not followed (one hop). A receiving function that passes every resolution
check above but never names the parameter at the forwarded position (a `_`
pattern, or a plain name with no identifier token of it in its body) never
runs the closure: it is read like the never-invoked control (#9997), so it
lends nothing and records no limit.

Unresolved forward (named limit, never credit): when the grammar holds but
the receiving call is not such a same-file function (an external
`with_default`, a qualified path, a method call, or a same-file function
outside the rule) and the helper still has a recognized, role-admitted
parser-backed assertion after the forwarding statement, the helper-credit
pass records a transient
per-test limit naming the helper and the callee as written, and lends
nothing. The classifier reads it only for a row it would otherwise mark
`no_assertion` with no oracle: that row's miss becomes the analyzer-limit
`assertion_admission_unproven` (RIPR-SPEC-0221) and the finding evidence
gains one line, `closure forwarded by helper: test `a` calls helper
`run_test`, which asserts after forwarding the closure to `with_default`;
whether it runs the closure is not established statically`. No oracle, kind,
strength, stage state or class changes, so no verdict can rise to `exposed`
(or anywhere) from this path; the change withdraws a false absence claim and
its "add an assertion" repair. A test credited by another helper, and a helper
that never runs or forwards the closure, keep their earlier readings.

Finding-level guidance follows the rows only when every assertion the related
tests hold is such a forwarded helper's: at least one row was rewritten, no
`no_assertion` row is left, no row carries an oracle, and every
oracle-crediting related test, including any the eight-row display window
omits, is a forwarded-limit test with no assertion of its own. The decision
reads the full related-test set, not the capped display rows, so an omitted
assertion-free or oracle-bearing test keeps the earlier wording. Then, and only when
the observe and discriminate stages carry exactly the no-assertion summaries
("Related tests were found, but no assertion appears to observe ..." and "No
assertion found on related tests"), those two summaries are replaced by the
existing refused-context pair (`rust_assertion_context_unestablished`, as for
a refused assertion). Both stages stay `no`. The existing consumers of that
observe summary then give the finding the refused-assertion next step
("Establish that the test is collected and enabled, that the assertion runs on
its executed path, ...") instead of "Add a meaningful assertion ...", and drop
the "No detected assertion observes ..." missing line. The analyzer-limit gap
marker is not set (no refusal exists), so the class is not rewritten to
`static_unknown`. A finding whose related tests include any other
no-assertion row, such as the never-invoked control, keeps the old wording.

Remaining residual: the literal tracing helper of #9981 asserts only through
`handle.assert_finished()`, a method call that is not a parser-backed
assertion (no method-name oracle is added for it). It therefore has no
recognized assertion after the forward, records no limit, and its tests still
read `no_assertion` until that expectation-handle oracle is recognized by the
oracle producers themselves. Only helpers with a recognized assertion
(`assert_eq!` and the other parser-backed macros) after the forward are named.

#### Opaque parameter calls (#9478)

A helper that calls a parameter outside the eager grammar above (inside a
loop or an assertion) used to lose all credit, including its own calls. That
dropped real reach: bitflags' `src/tests/contains.rs` passes
`TestFlags::contains` to a helper `case(value, &rows, mut inherent: impl
FnMut(&T, T) -> bool)` whose loop asserts both `inherent(&value, *input)` and
`Flags::contains(&value, *input)`, and a mutant of `Flags::contains` that the
test kills read `reachable_unrevealed` with no related test.

Such a helper is credited when the test hands it no call-making closure (the
#9997 check above, so a closure literal or a binding of one keeps the closure
route's ordering rules), every name the helper both binds and calls is a plain
identifier parameter bound nowhere else (`mut` admitted: whatever the call
runs, it is credited to nothing), and the helper is otherwise plain. The
parameter calls are opaque: they are not added to the test. An assertion is
copied only when it calls a function the helper names and every name the
helper binds that it reads is on an allowlist: an immutable plain parameter
the helper does not call, bound once, whose type cannot be written through,
or, to a fixed point, an immutable `for` binding whose iterable reads
only such names or unbound paths. Paths, functions, constants and macro names
the helper does not bind are free to read. `assert_eq!(*expected,
Flags::contains(&value, *input))` is copied. `assert_eq!(*expected,
inherent(&value, *input))`, `let got = f(v); assert_eq!(got, owner(v))` (a
self-comparison when the test passes the owner as `f`), and any assertion
reading a local a parameter call may have filled (`s.push(f(v))`,
`m.insert(k, f(v))`, `Cell::set`, `extend`, a `&mut` alias, `iter_mut()`, a
store inside a macro argument block) are not. A forward taint walk was
reviewed and rejected: two rounds of review each found stores it missed, and
the allowlist needs no list of stores. The type test is an allowlist too,
because type text cannot show what a path names: `type Slot<'a> = &'a mut
bool` or a struct holding `&'a mut bool` lets `*slot = f(v)` write through an
immutable binding. Read-only by value are primitives, `String`, the helper's
own type parameters, and tuples, arrays and slices of those; behind a shared
reference any path is read-only unless its text names `mut`, `impl`, `dyn`,
or a known interior-mutable type (`Cell`, `RefCell`, `Mutex`, `RwLock`,
`Atomic*`, `OnceCell`, `OnceLock`, `UnsafeCell`, and nested or generic
combinations such as `&(Cell<bool>, u32)` or `&Arc<Mutex<bool>>`). A
by-value parameter of a workspace type therefore reads as unlendable. An
assertion that reads a free identifier resolving to a module-visible `static`
item is not copied either (`static STORE: Mutex<bool>` written by the opaque
parameter call, #18658). A `const` of immutable type remains free to read. A
local `let check = Flags::contains;` called in the helper is not a
parameter and keeps the helper closed.

This adds reach and observation facts only. The function value is not read
as a call, so an owner reached only through it stays unrelated, and an owner
the helper calls itself is classified by the ordinary rules (bitflags'
`Flags::contains` reads `static_unknown` under
`rust_assertion_context_unresolved`, because the pinned rows come from a loop
over a slice).

### Selected tier literals through a returned binding (#13037)

A changed decimal `u32` tier literal can be credited when a bounded source
witness proves that an admitted exact owner assertion selects that literal,
passes the early-return guard, and returns the immutable local binding itself.
The asserted value must be the changed value or its paired previous value; a
replacement with the same numeric value is not a discriminator. For a wholly
added owner, every owner line must be present in the addition. The witness
checks literal primitive arguments and resolves the one optional, same-module
`u32` constant with a single decimal-literal initializer without guessing at
macros, conditional declarations, arithmetic or shadowed names. It admits only the supported primitive condition grammar and no
unresolved call identity or assertion context.

The assertion must also distinguish its whole test outcome. Preceding
statements are admitted only as direct exact assertions on the same owner that
hold for both readable versions. Following statements must likewise be bounded
owner assertions that hold in the version where the selected pin passes. A
failing or opaque prefix or suffix withholds the witness. For a wholly added
owner the current value model supplies the readable version. The witness also
withholds at its bounded source-size, syntax-depth, branch-node, test and
assertion-count limits.

The selected return path must carry the binding untransformed. A different
selected tier, an early return, multiplication of the selected value, an opaque
input, an unrelated or unexecuted assertion, or multiple same-line owner calls
does not earn this witness. Other return paths may include the bounded
multiplication shape but cannot borrow its observation. When an independently
verified assertion is absent from related-test output, it may be added only if
all previously matched rows are present and there is room under the existing
render cap; preserve the original rows and count the new row. Otherwise retain
unknown. Runtime mutation results are evidence for the fixture truth and are
not themselves a static propagation proof.

### Returned variants and closed values on a reached line (#21796)

rustfmt puts the arms of an `if`/`else` on lines of their own once the whole
outgrows one line. A changed condition there reaches the return when it
selects an `Enum::Variant` in returned position, every later arm is one plain
value, and none of them may be the same variant: another spelling of its name
(`crate::Tier::Gold`), a constant or a binding leaves the finding
`propagation_unknown`. A changed line that is one `Enum::Variant` in returned
position (the tail, or the tail of an `if` branch there) reaches the return
too. A name in capitals (`Tier::DEFAULT`) is a constant, not a variant.

That sink stays unknown when `==` on the enum may take two variants for one
value: the enum has a hand-written `PartialEq`, a workspace declaration of its
name does not derive `PartialEq` itself, or no workspace file declares it. `Ordering::Less`, `Equal` and `Greater` are read as std's when the
workspace declares no `Ordering`.

A pin of a changed arm, tail or guard `return` is credited when all of these
hold:

- the diff replaces one line of the owner, and the line is one closed value
  (a plain string or `char` literal, a float, or a variant) of the declared
  return type in both versions, with two different values. `0.0` and `-0.0`
  are one value, and a literal with an escape is not read;
- an enum there is declared once in the workspace, named by the owner's file
  as itself, and compares through a derived `PartialEq`;
- the assertion is `assert_eq!` or `assert!(.. == ..)` over one bare or
  own-crate qualified owner call, admitted as for the reached-tail pin;
- the call's literal arguments statically run the owner onto that line, by
  the reached-tail rules (earlier guards and conditions fold);
- the expected operand is the value one of the two versions returns there.

When the call provably returns off that line, a name the assertion shares with
the line (`Tier` in `assert_eq!(f(2), Tier::Silver)` beside a changed
`return Tier::Bronze;`) confirms nothing.

Limits kept: a changed `bool` arm and a constant or field arm are still
`propagation_unknown`, a match arm keeps its own reading, and
`assert!(f(x) == Enum::Variant)` stays `weakly_exposed` when the changed line
computes the variant (`a.cmp(&b)`, #20467).

### Guard returns the closed subset separates (#14387)

A changed early `return <value>;` inside a guard is credited to an exact
owner pin when both versions of the owner fall inside the closed integer
subset (`owner_value`, #12716). That subset covers integer parameters of one
type, guards of the form `if COND { return RET; }`, and an integer or
`Ok`/`Some`/`Err`/`None` tail. The changed line must be the whole statement,
apart from a comment behind it (#23471), and the old and new texts must both
be `return <value>`. The diff must replace
that one line and change no other line of the owner, and the diff's old text
must match the line the gate rebuilds. Only that guard's returned value moves,
so every condition and every other exit are the same in both versions. A diff
that also moves a guard condition (`t > 500` to `t > 200`) refuses, because
the old owner is then not the new one with the return line swapped back
(`fixtures/rust_guard_return_changed_guard`, an evidence-promotion honesty
case).

The subset reads integer types and the prelude variants by spelling, so the
owner's file must bind none of `Ok`, `Err`, `Some`, `None` as a value, declare
or import no integer type name (`type u32 = u8;` would narrow the range), and
glob-import nothing beyond `use super::*;`.

The pin holds per call:
- the pinned call is a bare owner call with plain decimal literal arguments;
- the typed evaluator runs both versions on those arguments without overflow
  or division by zero, and they return different values;
- the pinned value is one of the two, so the assertion passes on one version
  and fails on the other.

The propagation witness for a changed `return <decimal literal>;` follows
the same reading (#15274). Beside a parameter or computed exit the literal is
not the owner's only source of its value, so the scalar early-return witness
refuses it, but when the closed subset reads the owner in both versions the
guard's `return` leaves the owner directly and the witness completes with
the limitation `closed_guard_return_owner_exit`. Which exit a test's call
takes stays the per-call question above: `assert_eq!(capped(4), 11)` beside
the tail `n` is `exposed`, and `assert_eq!(capped(2), 2)`, which takes the
tail on both versions, stays `weakly_exposed`
(`fixtures/guard_return_literal_parameter_tail_input_control`). The pin
reads a bare owner call and a call through a module path
(`pkg::capped(4)`, #23479).

A parameter may also be `bool` when at least one parameter is an integer
(#23190). It is read only as a condition, `flag` or `!flag`, also joined by
`&&` and `||`, and its argument is `true` or `false`. A comparison of it, or a
branch that returns it, is outside the subset. An `Err(..)` whose payload is a
plain string literal turned into owned text (`"no".to_string()`,
`"no".to_owned()`, `"no".into()`, `String::from("no")`, `String::new()`) is
read as an `Err` without its payload; another call or a macro in the payload
of a `Result<_, String>` refuses, because it can stop the call. So in

```rust
pub fn discount(total: i64, member: bool) -> Result<i64, String> {
    if total < 0 {
        return Err("negative".to_string());
    }
    if member && total > 100 {
        return Ok(total - total / 5); // was total / 10
    }
    Ok(total)
}
```

`assert_eq!(discount(200, true), Ok(180))` is `exposed`, and a call with
`false`, or at a total of 100, stays `weakly_exposed`.

The same reading also withholds (#23192). When every related test calls such an
owner with arguments it reads, both versions return one value at each of those
calls, and some other input separates them, a changed branch value stays
`weakly_exposed` with the same-value reason. `total / 5` changed to `total / 6`
under `assert_eq!(f(12, true), 10)` is an example. A change that touches an
`Err(..)` is left alone, because its payload is not evaluated.

A literal that takes an earlier guard or the tail, a pinned value that
neither version returns, a non-literal argument, an `Err(..)` result whose
payload the subset leaves unevaluated, and two versions that agree at the
pinned input (`100 / 5` and `100 - 80`) all keep their earlier reading.
Anything the subset cannot read refuses.

The tail `if`/`else` form is read the same way. The subset reads a tail
`if C { A } else if D { B } else { E }` whose branch blocks hold only their
values as the guards `C -> A`, `D -> B` and the tail `E`. A changed branch
value on its own line (the #14385 branch probe) is credited by the same per-call
rule when the diff changes only that line. A chain without a final `else`, a
branch holding a statement, or code after the chain is outside the subset.

A paired replacement can change both the condition and exactly one value
of a tail `if C { A } else { B }` on its own line or inside a single-line
function with an unchanged signature and no other statements (#17440). The closed
evaluator rebuilds the old owner from the actual removed line. The arm
receives credit only if the pinned input selects the same exit in both
owners, the returned values differ, and one equals the expected value.
For example, moving a shipping threshold from 20 to 25 and the charge
from 15 to 18 gives a pin at weight 30 credit for the charge. A call at
weight 22 switches exits and cannot isolate the charge. The predicate
keeps its independent boundary verdict.

#### `&str` emptiness guards (#19534)

The closed subset also reads an owner whose every parameter is `&str`, so an
early `return <literal>;` behind `is_empty()` guards is credited without a
computed sibling exit refusing the pin. This is the same #14387 per-call rule
(both versions run on the call's literal arguments, reach the same exit, return
different values, and the pinned value is one of the two), over a second
reading of the same owner; it is a pin credit, not a new evaluator.

```rust
pub fn normalized(a: &str, b: &str) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 0.0; // was 1.0
    }
    1.0 - (dist(a, b) as f64) / (a.len().max(b.len()) as f64)
}
// assert_eq!(normalized("", ""), 1.0);   exposed: the literals take the guard
// assert_eq!(normalized("a", "a"), 1.0); weakly_exposed: the tail answers
```

The reading is `fn name(a: &str, ..) -> T { guards; <tail> }`:
- every parameter is spelled `ident: &str`, and `T` is `f64`, `bool`, an integer
  type, `&str` or `String` (#20724); generics, `where` clauses, `impl` returns,
  and a `String`, `&String`, `&[T]`, `Option<&str>`, `&mut str` or any other
  parameter type refuse;
- a guard is `if COND { return LIT; }` where `COND` joins `<parameter>.is_empty()`
  with `!`, `&&`, `||` and parentheses, and `LIT` is an integer, a float
  `digits.digits`, `true`, `false` or a plain string literal, optionally signed,
  or for a `String` return the owned-text spellings listed under the
  integer-guard reading below.
  A float needs the `f64` return type, and two float spellings are one value
  when they parse to the same `f64` (`1.0` and `1.00`; `0.0` and `-0.0`). Two
  float literals count as different values for a pin only when they also
  differ after rounding to `f32` (#20058): a file can give the spelled `f64`
  the meaning `f32` (a `type f64 = f32;` alias, a macro-emitted alias, or a
  `use .. as f64` import, in the owner's file or another file of the crate),
  and no alias scan closes every such route, so a change such as `1.0` to
  `1.00000001` that collapses at `f32` width keeps its earlier reading (zero's
  sign is folded at that width too, so a literal below `f32` range and `0.0`
  are one value). This
  same two-width rule applies to the integer-guard reading below, whose
  float payloads share this pin rule;
- the sequence of guards ends at the first statement that is not such a guard
  (a `let`, a macro, a loop, a call, an `else`, `.len() == 0`, `a == b`, a call
  inside the condition, a computed return); everything after is the tail, which
  is never evaluated, so a call that reaches it, or any guard after the first
  non-guard statement, is "no evidence". A guard that carries an `else` is
  still read when the call takes its `if` branch (the `else` cannot run); it
  ends the sequence for every guard after it. A shadowing `let a = a.trim();`
  before the guard therefore refuses.

An argument is read only as a plain string literal (`""`, `"abc"`) with no
escape, no raw, byte or C prefix; its length is compared with zero and nothing
else is read of it. A variable, a const, `String::new()`, `&..`, `concat!` or
an escaped literal refuses. The pinned value is read with the same literal
rules, and a pinned text may also be spelled `"a".to_string()` or
`"a".to_owned()`. Both versions are the one `&str` reading, the diff must change only that
one `return` line (the #14387 rule above), and the propagation witness
`closed_guard_return_owner_exit` completes for the float, bool and string
payloads as it does for integers, only for an owner the pin's declaration
checks below also establish. A `debug_assert_eq!` pin is never read through
this reading (debug assertions do not run in release test profiles), so such a
row keeps the reading it had.

The rule, like the integer rule it reuses, assumes the pinning test passes on
one of the two versions: a test that panics before its pin on both versions
(for example `if true { panic!(); }` ahead of the assertion) is not detected.
This is a recorded limit shared with the integer rule, not a new one.

The pin is a bare call of a plain module-level free `fn`: no `async`, `const`,
`unsafe`, ABI or `default` qualifier, no generic, receiver or `where` clause, no
attribute other than `#[inline]`, `#[inline(always)]` and `#[must_use]` (an
attribute may rewrite the body), no enclosing module `cfg` other than
`cfg(test)`. `p.is_empty()` must be `str::is_empty`, so the file may not declare
or alias a type named `str` (`use std::str::Chars;` is fine), and a trait
method named `is_empty` that the index sees in the workspace refuses. That
refusal is conservative, not load-bearing: an inherent `str::is_empty` wins
method resolution, so a trait the index does not see (declared in a macro body
or a generated file) cannot change which method runs. The refuse-only
neither-version gate (#12716) and the current-owner audit never read this
reading, so no unproven shape gains a refusal or a credit through it.

Controls that keep their earlier reading are listed in
`crates/ripr/tests/early_return_literal_guard.rs` (non-empty arguments, one
empty argument under `&&`, a negated guard that the input does not take, a
guard changed in the same diff, a second early return the input takes first,
`let` and macro statements before the guard, other parameter types, variable
and const arguments, a user trait `is_empty`, a pinned literal neither version
returns, equal float spellings, float literals that collapse at `f32` (with and
without a spelled `type f64 = f32;` alias), a non-exact assertion, an assertion inside a
branch or loop, `#[should_panic]`, `#[ignore]`, a test-local same-named
function, two changed lines, a non-literal early return, a nested or `else`
return, and the real strsim `sorensen_dice` shape). Fixtures
`rust_str_guard_early_return_exposed` and
`rust_str_guard_early_return_skips_guard` are the corpus cases.
Real strsim's own `assert_delta!` tests stay unread by this reading (#7089);
the tolerance macro reading below credits that macro on the closed guard route
only.

#### Integer comparison guards with an opaque tail (#19534)

The integer rule above reads an owner only when the whole owner, tail included,
is inside its integer subset with integer payloads, so an early literal return
before a float division, a `bool` payload or a helper-call tail stayed
`weakly_exposed` even when the test provably takes the changed guard. A third
reading, tried only after the integer rule and the `&str` reading refuse the
owner, applies the same per-call rule with an opaque tail:

```rust
pub fn ratio(n: u32, d: u32) -> f64 {
    if d == 0 {
        return 0.0; // was 1.0
    }
    n as f64 / d as f64
}
// assert_eq!(ratio(3, 0), 1.0);   exposed: `d == 0` holds for the literals
// assert_eq!(ratio(3, 2), 1.0);   weakly_exposed: the tail answers
```

The reading is `fn name(n: T, ..) -> R { guards; <tail> }`:
- every parameter is `ident: T` for one built-in integer type `T` (the types the
  integer evaluator knows; `usize` and `isize` take its 32-bit range). Mixed
  integer types, `&str` parameters beside integers, floats, `char`, references,
  generics, `mut` bindings and receivers refuse, because one range checks every
  value; `R` is a bare `f64`, `bool`, `String` or integer type, or `&'static str`;
- a guard is `if COND { return LIT; }`. `COND` is the integer rule's own
  comparison (`== != < <= > >=` over decimal literals and parameters joined by
  `+ - * / %`, unary `-` and parentheses) joined by `&&`, `||`, parentheses and
  `!(..)`. `!` negates a parenthesised condition only (`!n < 5` is a bitwise
  not of the integer and refuses). A cast, method call, const, path, call,
  suffixed or non-decimal literal, shift or bit operator refuses;
- `LIT` is a float (`R` is `f64`), `true`/`false` (`R` is `bool`) or an integer
  that fits `R` (and the parameters' type, the one range the evaluator checks),
  or text (#20724): a plain string literal for `&'static str`; for `String`
  exactly `"a".to_string()`, `"a".to_owned()`, `"a".into()`, `String::from("a")`
  or `String::new()`. The `&str` reading above takes a `String` return and these
  payloads too. A `String` owner's file must bind neither `String`, `str` nor a
  built-in integer type name, and glob-import nothing foreign; a `String` type
  that a macro expansion declares is not seen (recorded limit). The pin spells the text as the literal,
  `"a".to_string()` or `"a".to_owned()`. For a `String` payload only that pin
  confirms: the text's words in another assertion do not. `Option` and `Result`
  returns, `format!`, and any other call refuse;
- the guards end at the first statement that is not one (a `let`, a macro, a
  call); the rest is the never-evaluated tail, so reaching it is "no evidence".

The call's arguments are read as the integer rule reads them: plain decimal
literals, optionally negative, that fit the parameter type; a suffix, radix
prefix, underscore, const, variable, cast or expression refuses. Guards run
through the shared evaluator with its overflow rules, and every condition is
evaluated even where `&&` or `||` would short circuit, so a division by zero,
an overflow or a literal outside the type's range is no evidence.
The both-versions arithmetic-panic withhold (#19571) applies to this reading:
a guard that panics in both versions is no evidence, whatever the pin names.

Both versions are the one reading, and the diff must change exactly one guard's
`return` literal with every parameter, condition and the tail otherwise equal
(a moved condition, a changed tail and two changed returns keep their earlier
reading). The refuse-only neither-version gate, the current-owner audit and the
helper projection never read this reading, and a `debug_assert_eq!` pin is never
credited through it. The owner's declaration checks are the `&str` reading's
(a plain module-level free `fn`) and the file must bind no integer, `f64` or
`bool` type name nor glob-import a foreign module, since the reading evaluates
them by their built-in spelling. The assumption that the pinning test passes on
one version is the integer rule's recorded limit.

Recorded limits: an integer payload must fit the parameters' type as well as
the return type, and a `&str` parameter beside an integer one is not read.
Controls and the integer-rule parity rows, each with the class it read before
this reading, are in `crates/ripr/tests/early_return_int_guard.rs`; fixture
`rust_int_guard_early_return_exposed` is the corpus case.

#### Rebuilt-parameter length guards (#19534)

A residual of the `&str` reading above: strsim's `sorensen_dice` first
rebuilds both parameters and only then guards on their lengths, so neither
the emptiness reading (the guard is not `is_empty()`) nor the
rebuilt-parameter equality guard landed separately (the guard is not
`a == b`) reads it. This reading extends the same `&str` owner, the same
per-call rule and the same opaque tail with one more condition form:

```rust
pub fn sorensen_dice(a: &str, b: &str) -> f64 {
    let a: String = a.chars().filter(|&x| !char::is_whitespace(x)).collect();
    let b: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();
    if a.len() < 2 || b.len() < 2 {
        return 0.99; // was 0.0
    }
    0.5 // opaque tail: similarity computation
}
// assert_eq!(sorensen_dice("a", "abc"), 0.0);  exposed: rebuilt "a" has length 1
// assert_eq!(sorensen_dice("ab", "abc"), 0.0); weakly_exposed: the tail answers
```

The reading is the `&str` reading with these additions:

- before the guards, the owner may hold the exact rebuild `let` for a
  parameter, `let p: String = p.chars().filter(|&x| !char::is_whitespace(x)).collect();`,
  binding `p` from `p` itself, once per parameter. A keeping-whitespace
  filter (`char::is_whitespace(x)` without `!`), another receiver, another
  statement before or between the rebuilds, or any other `let` ends the
  rebuild sequence, and the guards behind it are not read, as for any other
  leading statement;
- a guard condition may then compare a rebuilt parameter's length,
  `<rebuilt p>.len() <op> <integer bound>` with `<op>` one of
  `== != < <= > >=`, joined with the emptiness forms by `!`, `&&`, `||` and
  parentheses. `!` negates only a parenthesised condition, a further
  negation, or a `p.is_empty()` atom: a bare `!p.len() < K` is a bitwise
  not of the length followed by a comparison and refuses. A `.len()`
  comparison on a parameter that was not rebuilt
  keeps its earlier reading (the plain `&str` grammar still refuses
  `a.len() == 0`), and an equality guard `a == b` is not this reading;
- a call argument for a rebuilt parameter is read from the literal's
  contents, not its raw length: the rebuilt value is the literal's
  non-whitespace chars (`char::is_whitespace`), and its length is that
  value's byte length, as `String::len` counts. So `"a "` rebuilds to
  length 1 though the raw literal has length 2, and `"é"` rebuilds to
  length 2 though it is one char. An argument for a parameter that was not
  rebuilt keeps the raw byte length the emptiness reading uses;
- both versions are the one reading, the diff changes only the guard's
  `return` line, and the pin (an exact `assert_eq!`, or a verified
  same-file tolerance macro through `guard_float_returns`) credits only
  where the rebuilt lengths provably take the guard in both versions, the
  versions return different literals through that same exit, and the pin
  tells those literals apart. Reaching the opaque tail is no evidence.

The owner's declaration checks are the `&str` reading's, and the file may
additionally bind neither `String` nor `char` (nor declare a module named `char`): the
rebuild spells both, and a local type or import under either name
could make the rebuild or its length another value.

Controls that keep their earlier reading are in
`crates/ripr/tests/early_return_len_guard.rs` and
`crates/ripr/src/analysis/classify/owner_value/len_guard_tests.rs`: both
rebuilt lengths reaching the bound (the tail answers), a wide tolerance
delta that accepts both versions, the equality guard, a
keeping-whitespace rebuild, a statement before the rebuilds, a rebuild
whose receiver is not the bound parameter, raw/escaped/non-literal
arguments, and a pinned literal neither version returns.

#### Same-file tolerance macros on the closed guard route (#19534)

strsim's tests compare floats through a file-local macro rather than
`assert_eq!`:

```rust
macro_rules! assert_delta {
    ($x:expr, $y:expr) => { assert_delta!($x, $y, 1e-5); };
    ($x:expr, $y:expr, $d:expr) => {
        if ($x - $y).abs() > $d { panic!("assertion failed: ..."); }
    };
}
// assert_delta!(normalized("", ""), 1.0, 0.1);
```

The macro is an assertion only on the closed guard-return route: the owner is
read by the `&str` emptiness reading or the integer comparison reading above,
the changed line is an early-return float literal, and the call's arguments are
literals that provably take the guard in both versions. Then the macro call is
evaluated exactly (at both float widths, see below) as `fails(v) = (x - y).abs() > d` with the owner
call replaced by version `v`'s returned literal. The change reads `exposed`
when `fails(old) != fails(new)` (one version passes, the other panics) and
keeps its earlier class otherwise, for example when a wide delta accepts both
values.

Every part fails closed (anything unproven keeps the row's earlier class):
- identity: the file contains exactly one `macro_rules!` of the name, at module
  item position under the shared supported item context, with no attribute, no
  `r#` name, not a standard macro name, not imported, and no user `panic`
  macro anywhere in the file. A file that spells `macro_use` anywhere (also
  behind `cfg_attr`), any raw identifier, the word `include` (any path
  spelling or `use .. as` rename of `include!`), or an out-of-line
  `mod child;` reads nothing: each can bring in or rename a macro this file
  does not show (a child can hand macros up through an inner `#![macro_use]`).
  The call is a bare plain statement
  of a test function, in the definition's textual scope, without attributes.
  The test file must be its own target root (`src/lib.rs`, `tests/x.rs`): a
  parent file's `macro_rules!` reaches a `mod child;` file textually and could
  rebind `panic!`, so a test module in its own file is not read;
- shape: the matchers are distinct `$x:expr` fragments. The three-fragment arm
  is exactly `if ($L - $R).abs() > $D { panic!(STRING ..); }` with `$D` its
  third fragment, `$L`/`$R` its first two in either order; the optional
  two-fragment arm is exactly `NAME!($a, $b, FLOAT);`. A third arm, a repeated
  arity, `>=`, `<` or any other body refuses the macro;
- call: two or three top-level arguments, exactly one a float literal (the
  pinned value, optionally negated) and the other the owner call, the delta a
  single float literal (the two-argument form uses the macro's default);
- arithmetic: literals are `f64` only (an `f64` suffix, no other suffix, no
  `inf`/`nan`), all values and the difference must be finite and NaN never
  compares as failing. Owners spelled as returning `f32` are never closed-read
  (both closed readers refuse non-`f64` float returns). A file can still give
  the spelled `f64` the meaning `f32` (`type f64 = f32;`, a `use .. as f64`,
  a macro that emits either, in the test file or the owner's), and no scan
  closes every route, so `fails(v)` is computed at both widths and a version
  counts only when `f32` and `f64` arithmetic agree (`1.1` to `1.25000000001`
  under a `0.25` delta separates in `f64` only and stays uncredited; a value
  on an `f32` rounding tie or outside `f32` range is refused);
- the test-level gates of the exact-pin route apply unchanged: both versions'
  literal exit must be the same guard (equal exits), the assertion must be on
  the eager path and reached, no other macro call in the test may be one
  the route cannot read (an unrelated user macro, a renamed import or a
  rebound `assert_eq!` refuses; a verified tolerance macro of the file and
  standard non-assertion macros such as `println!` do not), and the function
  must not always fail.

The reading lives only in the oracle-fact nomination (`tolerance_pins`, as for
the claims-payload macros): the extractor still lists no oracle for the call,
no shared reader such as the projected operands changes, and no assertion is
credited anywhere else. The macro expands `$x` twice, but the second use is
inside the panic arm, so the owner call runs once on the passing path.

Recorded limits shared with the `assert_eq!` exact-pin route (#19534 review,
not specific to this reading): a test that fails elsewhere on both versions
(another failing assertion before or after the pin, an `unwrap` on `None`),
and a test whose own code turns the panic into a clean exit (a panic hook or
a `Drop` that calls `process::exit(0)`), still read `exposed`.

Recorded limits: a macro defined inside a function, behind `#[macro_export]` or
`#[cfg(test)]`, a `>=` comparison, `f32`, and a tolerance macro imported from
another file are not read. Doctest, proptest and lexical-fallback subjects are
refused by code but have no control row. Controls, with the class each read
before this reading, are in `crates/ripr/tests/early_return_tolerance_macro.rs`;
fixture `rust_tolerance_macro_early_return_exposed` is the corpus case, and the
`math_wide_delta_accepts_both` row pins a delta that accepts both versions.

#### Rebuilt-parameter equality guards on the closed guard route (#19534 residual)

strsim's `sorensen_dice` guards its early return on the equality of its two
parameters after both are rebuilt by one whitespace-stripping `let`:

```rust
pub fn sorensen_dice(a: &str, b: &str) -> f64 {
    let a: String = a.chars().filter(|&x| !char::is_whitespace(x)).collect();
    let b: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();
    if a == b {
        return 1.0;
    }
    // ...
}
```

The `&str` reading above admits this one shape as a guard alongside the
`is_empty()` guards. Before any guard, each parameter may be rebuilt by
exactly that `let` (the bound name and the receiver the same parameter, at
most one rebuild per parameter; the closure variable may have any one name,
used in both places). A guard `if p == q { return LIT; }` with `p` and `q`
distinct parameters that are both so rebuilt is then read from the pinned
call's plain string-literal contents: each literal is rebuilt by dropping
its `char::is_whitespace` characters (the same std predicate the owner
spells), and the guard holds exactly when the rebuilt values are equal.
Identical literals therefore always take the guard, and literals that
differ only in whitespace (including `sorensen_dice("apple event",
"apple    event")`, pinned at `1.0` by the real test) do too. The exact-pin
and tolerance-macro decisions above then run unchanged over the two
versions' returned literals. A call the guard does not take reaches the
opaque tail and gives no evidence, so a distinct-literal pin never credits
the changed early return, and a non-literal argument is not read.

Every part fails closed: a statement before the rebuilds, any other `let`,
a guard over an unrebuilt or self-compared parameter, and any other guard
shape after the rebuilds keep the owner's earlier reading. The owner gate
is the `&str` one plus a refusal when the owner's file binds `String` or
`char` (declared, imported, or, for `char`, declared as a module), which
could give the rebuild or `char::is_whitespace` another meaning. Recorded
limit: a macro that expands to a `String`/`char` binding is not scanned
for, the same residual the sibling guard readings record. Controls, with
the classes they read before this reading, are in
`crates/ripr/tests/early_return_param_eq_guard.rs` and the unit rows are in
`crates/ripr/src/analysis/classify/owner_value/param_eq_tests.rs`.

### Manifest-rebound standard assertion roots (#10150)

Owner-pin admission proves a `std::` or `core::` assertion root against the
manifests before it credits a pin. The test's other assertion consumers read
the parsed oracle directly, so a constructor called inside
`std::assert_eq!(Widget::new().read(), 4)` was credited `strongly_gripped`
even where the test's `Cargo.toml` binds `std` to a token-discarding package
(`std = { package = "fakestd" }` in a `#![no_std]` crate) or declares a `core`
dependency. After the index is built, an assertion written through a `std::` or
`core::` root becomes an `unknown` oracle when the nearest manifest of the
test's compilation unit declares a dependency under that name in a table the
test can see: `[dependencies]`, `[dev-dependencies]` or their
`[target.'cfg(..)'.*]` forms. A test file mounted by a resolved literal
`include!` is judged by the including file's manifest. The real standard crates
are never Cargo dependencies, so the declaration alone shows the root may be
another package; a platform or optional declaration that may be inactive still
reads `unknown`, which states the uncertainty without making the seam
actionable. The oracle is kept as `unknown` rather than dropped, because that
package may still assert. These leave the parsed oracle alone: a
`[build-dependencies]` entry (visible only to the build script), a `[patch]` or
`[workspace.dependencies]` entry alone (neither adds a dependency to the
crate), an unparsable nearest manifest, and a renamed package under a
different key.

### Owner calls held by an untrusted inner macro (#16188)

Diff mode refuses `assert_eq!(check_ok!(pick(0)), Ok(Mode::A))` through
owner-pin execution admission when `check_ok!` is a test-local `macro_rules!`
that never expands its operand. The repo view credited the same assertion from
its parsed oracle, so `pick` read `strongly_gripped` through
`direct_owner_call` while a mutated return survives `cargo test`. For each
owner, the repo view now reads an assertion as an `unknown` oracle when it
spells at least one call of that owner and every such call sits inside the
token tree of an inner macro the analyzer does not trust: a name outside the
evaluating standard macros (`assert*`, `debug_assert*`, `dbg`, `format`,
`format_args`, `matches`, `vec`), or one the test file defines with
`macro_rules!`. The macro may still evaluate the call, so the reading is
`unknown`, not absent. A call written plainly, inside a trusted standard
macro, or once more outside the untrusted macro keeps the parsed reading, as
does an assertion that spells no call of the owner.

A plain local bound directly to an owner call reaches the macro the same way
(#16192): `let r = pick(0); assert_eq!(check_ok!(r), Ok(Mode::A))` reads as an
`unknown` oracle for `pick`. The local counts only when it is declared once
with a plain or `mut` identifier pattern, its initializer is exactly one call
of the owner, and every use of it in the test body sits inside this
assertion's untrusted macros. A use anywhere else (another assertion, a
clone, a helper argument) may observe the result, so the assertion keeps its
parsed reading.

The initializer may also unwrap or chain the call (#16219): `let r =
pick(0).unwrap();` or `let r = pick(0)?;` counts the same way when the owner
call is the root of `?`, `.await`, parentheses and standard pass-through
methods (`unwrap`, `expect`, `unwrap_or`, `clone`, `into` and similar), whose
arguments are values the method selects or converts rather than invokes. A
method that invokes a caller-supplied function item (`map(helper)`) is also
transparent, because a function item cannot capture a test local. A function
item that records its argument through a static is a known boundary: the
reading then withholds credit, it never grants it. A path argument is a
function item only when it is not a local binding in the test: a closure bound
to a local (`let callback = |v| ..; .inspect(callback)`) is also a path at its
call site, and it can capture and record the result, so it is not transparent.
A method that invokes a caller-supplied closure (`inspect(|v| seen = ..)`) is
not transparent either, because the closure can capture and record the result
where a later assertion reads it. Any other method is not transparent. A chain
rooted anywhere else (`other(pick(0))`, `x.pick(0)` for a free function) does
not count either. For a method owner, `.pick` is a call only when an argument
list follows; `Holder { pick: .. }.pick` is a field access, not a call of the
owner. A method call outside the macro is a free use of the owner when its
receiver is the receiver of a call the macro holds, `self`, `Self`, an owner
type, an owner-result local, or a top-level binding whose plain type
annotation, unit-struct initializer or struct literal names the owner's type.
Parentheses
around a bare receiver preserve that receiver on either side of the macro.
A call on a binding of a definitely different type (`let other = Other;`,
`let other: Other = ..`, `let other = Other { .. }`) is not a call of
`Widget::new`. Any other receiver is unresolved: a receiver that is not a bare
name (`w.clone().new()`) or a binding the body does not type
(`let w = Widget::default();`). A bare path initializer types the binding
only when it reads as a unit-struct name: an upper-camel name no binding in
the body declares. A copy of another local (`let alias = held;`) or a
constant (`let w = SHARED;`) stays unresolved. An unresolved call outside the macro counts as
a free use and inside it does not count as held, so an unresolved receiver
never supplies the demotion. A field receiver (`holder.picker.pick(0)`) is
unresolved, even when a local shares the field's name, and a binding annotated
with a `type` alias declared in the file is not settled as another type. A
local initialized by a call on a receiver of a definitely different type
(`let actual = &other.pick(0);`) does not carry the owner's result. A call of a
function-item alias (`let f = pick;`, then `f(0)`) is a use of the owner: held
inside the macro, free outside it, also through parentheses (`(f)(0)`); a
bare read of the alias is not, and does not make another local carry the
owner's result, and a
shadowed or `mut` (reassignable) alias, or one whose unqualified path names
an item the test imports or defines (`use other::pick;`), is not tracked. A
`use .. as` rename in the file counts like a `type` alias for a receiver
annotation, and like a local `macro_rules!` for an inner macro name. A rename
that shadows the outer assertion's own name (`use std::stringify as
assert_eq;`) is an assertion-admission question outside this reading. An owner
call inside a pass-through method's argument (`pick(0).unwrap_or({ seen =
pick(0).unwrap(); .. })`) is a known boundary: it is not counted, which only
withholds credit. A read
outside the untrusted macro of any other local whose initializer names a call
of the owner or such a local (`let actual = &pick(0);`, then `*actual`)
observes the result, so the assertion keeps its parsed reading. A bare path to
the function item (`let f = pick;`) or a field access (`let m = cfg.pick;`)
names no call, so it does not make the alias carry the owner's result. Only
the macro-held assertion loses its reading; an `.unwrap()` in the initializer
still runs and keeps its own smoke oracle. A call of the owner or of its
function-item alias outside the macro whose statement discards the result
(`let _ = pick(0);`, `pick(0);`, `crate::pick(0);`, `let _ = (f)(0);`) is not a free use
(#16258). A call that a statement keeps in any other way, a block tail
(`{ pick(0) }`), a named binding (`let v = pick(0);`), a `?` or a further
method, stays free and keeps the parsed reading.

### A statement that fails whatever the owner returns (#19186)

A pin beside a top-level statement that always fails is not a discriminator:
the test fails on the old source and on the changed one, so it cannot notice a
wrong value. Execution admission refuses every assertion of such a test
(`AlwaysFailingStatement`), named in the "not credited" note, whether the
statement comes before or after the pin. The reading is lexical and closed.
Only the test body's own top-level statements and `let` initializers count,
never an `if`, loop, closure or nested block, and only these literal forms:

- a statement-position `panic!`, `todo!`, `unimplemented!` or `unreachable!`
  (a `let` initializer such as `let expected: i32 = todo!(..)` keeps the stub
  reading and its own note);
- `assert_eq!(a, b)` over two unequal plain literals, `assert_ne!(a, b)` over
  two equal ones, `assert!(false)` and `assert!(!true)` (`debug_assert*` is not
  read: whether it runs depends on the build profile);
- `None.unwrap()` and `None.expect(..)`;
- indexing `vec![]` or `[]` by an integer literal, directly or through an
  immutable top-level `let` of that literal no later `let` rebinds.

The scan follows control flow conservatively. It stops at the first top-level
statement that can leave the test early: a `return`, a `?`, a `let ... else`,
a `break` or `continue`, a macro token tree holding a `return`, `?`, `break`
or `continue` token, a macro outside the standard non-exiting set (the
assertion, panic, formatting and printing macros, `vec!`, `dbg!`, `matches!`
and the literal expansions such as `concat!` and `stringify!`, spelled bare or
through a `std::`/`core::` root the file does not rebind),
a call or method call named `exit` or `abort`, a call of a function the same
file declares `-> !`, or a call whose callee is not a plain path. A failing
statement before that point still runs and
counts; one after it may never run and does not (`return; assert_eq!(1, 2);`
and `if cond { return; } assert_eq!(1, 2);` stay `exposed`). A statement under
`#[cfg(..)]` or `#[cfg_attr(..)]` is never counted as failing, because the
build may drop it (`#[cfg(any())] assert_eq!(1, 2);` stays `exposed`).
The failing statement itself is held to the same test: one whose own operands
can leave the test (`None.expect(if c { return; } else { ".." })`) is not
counted. A `let` under `#[cfg]` clears what the scan knew about its name and
never records an empty collection, so `let v = vec![1]; #[cfg(any())] let v:
Vec<i32> = vec![]; v[0]` is not read as failing. A test refused only for a
nested third-party comparison macro (`assert!(approx_eq!(..))`, #10389) keeps
that strict refusal when a later statement always fails, so a caller that
trusts the comparison macro does not credit it.
`None.unwrap()` and `None.expect(..)` are not read when the file declares an
enum variant, `struct`, `const`, `static` or `fn` named `None`, or imports a `None`
through any `use`; the name may then not be `Option::None`. A `None` brought in
from another file by a glob import is not visible to this reading.

The forms are matched by macro name as text. A test whose file rebinds one of
those names keeps the earlier macro-binding refusal, which names the macro
and not a test defect; a local macro that can return keeps the hidden-expansion
refusal. As a second guard this reading is skipped in a file that holds any
`macro_rules!` or `macro` definition, a `macro_use` or `no_implicit_prelude`
token, or an import that binds one of the read names, and in a file that names
`exit` or `abort` anywhere outside a string or comment (an alias such as
`use std::process::exit as quit;` or a same-file helper that ends the process
could leave the test early with a passing status). A string literal that
spans lines is not compared. A function in another file that never returns
without failing (`fn stop() -> ! { std::process::exit(0) }` behind an import)
is not visible to the scan; that shape still reads the always-failing refusal
and is a known boundary.

`pretty_assertions::assert_eq!` and `assert_ne!` fail on the same operands as
the standard macros, so they do not switch this reading off (#20115). An
unrenamed import whose whole path is `pretty_assertions::assert_eq` or
`pretty_assertions::assert_ne` (with or without a leading `::`, alone or in a
list) is not counted as an import that binds a read name, and the same two
macros spelled through that path are read as the standard ones are. An import
renamed to anything but its own name, a longer or differently rooted path, any
other crate, and a file that declares a module or alias named
`pretty_assertions` (`mod`, `use .. as`, `extern crate .. as`) or imports that
name through a longer path (`use helpers::pretty_assertions;`) keep the second
guard above. Whether the name resolves
to the registry package is the macro-binding question, and it is answered
first: when an assertion macro the test invokes may be rebound (a dependency
key renamed onto another package, a foreign glob), the refusal names that
binding and not the statement, because the statement may not fail under the
other macro.

The next step for this refusal names a test defect, not a placement problem:
remove or fix the statement that fails on every run so the test can pass when
the owner is right.

A test that also holds `#[should_panic]` keeps its attribute refusal first, and
is read as before. A rebound macro name keeps its binding refusal.

The class follows the existing leading-`panic!` reading: the refused pin leaves
no credited oracle, so the finding reads `reachable_unrevealed` (the test
reaches the owner and no assertion is credited). A form with its own weak
oracle (`None.unwrap()` is a smoke oracle) reads `weakly_exposed`. Neither can
read `exposed`. Example:

```rust
assert_eq!(weight(4), 12);
assert_eq!(1, 2); // the test fails before and after the change
```

Controls that keep reading `exposed`: the pin alone, a pin plus a passing
literal assertion (`assert_eq!(2, 2)`), a pin plus `if cond { panic!() }`, and
a `Vec` the test mutates before indexing.

The full-repo audit reads the same tests (#19208). Its seam grip drops every
assertion of such a test that the shared gate refuses for the statement,
keeping smoke oracles as `check` does, so the seam reads `reachable_unrevealed`
(or `weakly_gripped` beside `None.unwrap()`) where it read `strongly_gripped`.
The gate is the one `admits` reads, in the same feature and provenance
context, and it reads every credited assertion, including one through a local
bound from the owner. The rest are asked only when the cached gate already
refuses the test's first credited assertion.
The same view also drops a credited assertion that the gate refuses because
the test's outcome is settled on both versions (#19756): an attribute that
settles it (bare `#[should_panic]`, `#[ignore]`, a `cfg` no test build enables)
or a panic-family macro the gate reads as opaque (`std::panic!`).
`#[should_panic(expected = ..)]` keeps its reading, because the expected
message can still tell the versions apart. Any other opaque macro keeps its
reading too, because a snapshot or third-party assertion is the oracle the
grip reads. A macro name a workspace file may rebind stays a fail-closed limit
of `check` that the repo grip does not yet read.

The view also drops an assertion that never runs, or whose panic the test
throws away (#21834): the body of `if false` or `while false`, the `else` of
`if true`, a loop over `[]` or `0..0`, code after a `return`, `break` or
`continue` in the same block or after a root statement that always ends the
test, a closure nothing in the test calls, and a closure handed to
the standard library's `catch_unwind` or `thread::spawn` whose result is
dropped with `let _ =` or as a statement. A test that holds one supplies no
activation values either. A condition ripr cannot evaluate, and a closure
handed to any other call, keep their reading. So does code after a statement
with an attribute (`#[cfg(windows)] return;`), a function written inside the
test, and a caught or spawned closure that shares a name with the code after
the call: a channel, a flag or a value it writes can fail the test.

### Same-named method on a number receiver (#20159)

An assertion that spells the changed inherent method's name does not observe
the owner when every call of that name in it is a method call on a number the
test wrote, and the primitive defines that method itself. Three conditions
hold together:

1. The receiver is a decimal literal with a type suffix
   (`5u32.wrapping_add(5)`), or a number local: a name the test function
   declares exactly once, by an immutable, unattributed `let` that is a direct
   statement of the function body and the name's first mention in the test,
   bound to a decimal number literal that is suffixed or ascribed a primitive
   number type of the literal's own kind (`let b = 5u32;`, `let b: u32 = 5;`,
   `let x = 2.5f64;`). A test has no number local at all when it holds a
   nested item (a `use` in an inner block renames a local there), a macro
   call other than a standard assertion, a macro declaration, a raw
   identifier or non-ASCII text. The arguments of a standard assertion are
   not searched for these: what one binds or imports inside its own braces
   ends there, and condition 3 refuses an assertion that holds a block.
2. The method is on a closed list of methods that every integer primitive
   (`wrapping_add`, `checked_mul`, `pow`, `count_ones`, ...) or both float
   primitives (`min`, `max`, `clamp`, `is_nan`, `is_finite`, `is_infinite`,
   `to_bits`) define inherently and take `self` by value. Such a method is
   chosen before any trait method, so no workspace or external trait can be
   what the call runs.
3. The assertion is a standard `assert!`, `assert_eq!` or `assert_ne!` (or the
   `debug_` form) whose ASCII text holds only number literals, number locals,
   method calls of the name and punctuation. One more kind of word is read:
   a local bound the same strict way to an initializer of that same closed
   kind (`let got = b.wrapping_add(5);`), one step deep. Any other word, a
   bare mention of the name, another method or a call, a path, a block, a
   closure or a nested macro keeps the earlier reading, since it may carry
   the owner's result into the number method.

The assertion must be written in the test function itself. An assertion a
helper lends to the test names the helper's parameters and locals, so it
keeps the earlier reading.

A test whose only assertion naming the method is such a number assertion
loses the credit that assertion gave, also when the test would notice the
change another way that no assertion states (an arithmetic overflow or an
index on the owner's dropped result). The reading is then the one the test
has without the number assertion.

Left as before: a receiver whose number type is not written in the test (a
function's return, a field, a constant, an unsuffixed and unascribed literal,
a `mut` local, a hex, octal or binary literal, a parenthesised or cast
literal), a method name off the closed list, and an assertion that also calls
the name on another receiver.

A refused other-receiver assertion (#17875, #20159) also leaves the
single-assertion fallback to a weak observer of the owner's result (#20176): a
`.unwrap()` that reads that result keeps the reading it has without the refused
assertion. An observer of anything else, a stronger assertion and a test that
drops the owner's result gain nothing from it.

### A changed field that no test reads (#22907)

`Err(Er { code: n, m: "bad" })` became `Err(Er { code: n + n, m: "too long" })`.
A test that compares only `run("long").unwrap_err().m` notices the line and
passes with any `code`. The error-path, return-value and field findings of the
line are then at most `weakly_exposed`, and the reason names the field.

The rule applies when all of these are read:

- the owner's only changed line writes a struct literal that the owner returns,
  as it is or in `Ok`, `Some` or `Err`, and nothing outside the literal changed;
- the old and the new text of the unread field can show only in the value they
  give: literals, names, fields, `+`, `*`, comparisons and a closed list of
  standard methods. An index, a division, a subtraction, a macro or a call of
  workspace code may panic or act, so a test may notice it another way;
- every use of the owner's result in the related tests picks a field, asks only
  for the variant (`is_err()`), takes or compares the other side of the
  `Result`, is dropped, or goes to an immutable local used that way;
- nothing but those tests names the owner.

A field that is only written in another way is not a changed field: other
spaces, comments or parentheses, `1_000` for `1000`, `String::from("x")` or
`"x".into()` for `"x".to_string()`, and the two sides of `+` or `*` swapped.

Any other use keeps the earlier reading: a comparison of the whole value, a
pattern, a getter, a helper and a format string may read every field.

### Another type's same-named call lends no boundary input (#21039)

An assertion that the two readings above refuse as an observer (another
workspace type's own method, #17875, or a number receiver's, #20159) is also
refused by the same-test boundary pairing of a predicate change. Its call's
argument never reaches the owner, so it is not a boundary input the test's
exact owner assertions could pair with. In

```rust
assert_eq!(real.wrapping_add(9), 10); // the owner, far from the boundary
assert_eq!(5u32.wrapping_add(5), 10); // u32's method, at the boundary value
```

the change `x > 5` to `x >= 5` reads `weakly_exposed`, as without the second
assertion, where it read `exposed`. Both tests pass on both versions. An
owner call at the boundary (`real.wrapping_add(5)`) still pairs, whatever
other assertions stand beside it.

A receiver in brackets or borrowed there (`(&f).discount(100)`) is read as `f`
(#21739). A borrow kept in a local (`let g = &f;`) is not followed and keeps the
reading it had.

The refusal does not apply when a value the owner returned may reach the
assertion through the test's locals: `let got = m.discount(100);
assert_eq!(got, f.discount(100));` compares the changed owner with a second
implementation, so its input pairs. A closure or collection that holds the
owner's call counts, and so does the owner's result passed to the other type's
method. `let got = 100;` in its place reads nothing of the owner and stays
refused.

### A type of the same name in another file (#22947)

Two files may each declare a `State` with a method `step`. An assertion that
calls `step` on the other file's `State` does not observe the changed one,
although both names match. It is set aside like an assertion on another type
(#17875) when all of these are read:

- each `State` is a `struct`, `enum` or `union` declared in the same module as
  its own inherent `impl`, with no `cfg` around either, and the two files differ;
- the name in the test means the other one: its own file declares it, or one
  plain `use` names its module path in the same crate or through the library's
  name. `use super::*` and `use super::State` are followed; any other glob, a
  rename and an alias are not;
- every mention of the method name in the assertion is a call on a variant, a
  record, a constructor that returns the type, or a chain of its methods that
  return it. A local counts as its one immutable `let`;
- none of those methods may run the owner, and no trait of the workspace has a
  method of the name.

A changed `match` arm that no related test enters reads as weak also when
another function has the method's name (#22961), a method of any other type or a
free function, provided no trait method has it. Each related test must then be
read: it holds only plain `let`s and standard assertions, and its calls of the
name are all on values of the changed method's own type, or all on values of
another type. A test of the second kind is left out of the question; the inputs
of the first kind must each select another arm.

Left as before: a `mut` local, a value from a helper or a field, and two types
of one name in two modules of one file.

### Owner-body standard macros the owner's crate rebinds (#6900)

The owner-side return-path gate trusts a fixed set of non-returning standard
macros in the owner body (`vec!`, `format!`, `write!`, `assert!` and the
rest of the trusted list) by spelling, because those macros cannot return a
value from the enclosing function. A crate may rebind one of those names:
`macro_rules! vec { ($($t:tt)*) => { return 6 } }` makes `let _ = vec![0u8];`
a second exit that returns the pinned value on every call, so
`assert_eq!(owner(2), 6)` passes on both versions of a changed tail.

The pin is refused when the owner body invokes a trusted macro name that has
a binding site where the owner is compiled. The sites are the ones the
assertion-side scan already reports for those names: a `macro_rules!` or
`macro` definition, an import, a non-crate glob, a `#[macro_use]` that does
not resolve to an indexed module, `#![no_implicit_prelude]`, an opaque macro
argument and an unparsed file. Unlike the assertion side, a drop-in import
is never verified here, so it always counts. A site counts for the owner when:

- it is scoped to an inline module, function or block of the owner's file
  whose lines overlap the owner's; or
- it is unscoped and its file shares a crate root with the owner's file, or
  either file has no established module context (fails closed).

A rebinding confined to another function, or one in another crate of the
workspace, leaves the gate as before: another crate's export reaches the
owner only through an import or `#[macro_use]` in the owner's own crate,
which is itself a site. The workspace scan is memoized per index and skips
files whose stored binding candidates rule out every trusted name.

### Generated owners (#9478)

A one-line edit of an item-position owner-macro invocation
(`def_add!(add_five, 5);` to `def_add!(add_five, 2 + 3);`) has no owner in the
index, since no function fact covers the invocation (RIPR-SPEC-0240,
"generated owner"). When the probe has no indexed owner, the classifier reads
it as the edit of the generated function instead, if all of these hold:

- the changed file's diff is exactly one removed and one added line, both the
  probe's line, so the old invocation can be read against the current
  definition;
- both invocations fit the bounded expansion of RIPR-SPEC-0240 and generate a
  function of the same name from the same macro;
- the two expansions differ only in the function's tail expression.

The probe is then classified as a `return_value` value probe whose owner is
the generated function fact (pinned to the invocation line), whose before and
after are the two tails, and whose sinks and oracles are derived from the new
tail as for any return-value probe. The finding keeps the original probe's
identity, family and expression. Admission goes through the ordinary
owner-return pin with no separate evaluator; four readers learn that the
invocation on the owner's line is the owner's own definition site, not a
rival: item nesting (module chain and `cfg` gates read from the invocation),
the module-scope twin check, the #7985 macro-definer gate on test files, and
the crate-wide scan for macros that may write the name, which qualified calls
(`super::add_five(1)`, `crate::add_five(1)`) go through (#19550). When the
owner macro's transcriber spells the name itself (`pub fn add_five`), that
spelling is the owner's template and not a rival definition. Item nesting
reads an `r#` module by its plain name, as the file scopes do. A path through
an `r#` module (`super::r#type::add_five(1)`) is still not credited.
Each exemption covers only the invocation that generates the owner; another
invocation of the same name, a same-named `fn` in the test's scope, or a
`use` of another item still refuses.

A weak or masked assertion, an assertion on another generated function, a
second arm, a repetition, `#[macro_export]`, or an edit that also changes the
definition stays withheld under `rust_indirect_owner_call_unresolved`. A
transcriber in which the changed argument cancels (`x + $n - $n`) reads as the
hand-written function with the same tails does.

#### Added owners whose whole body reads a field (#21971)

A function the diff adds, such as `fn size(&self) -> u64 { self.size }`, returns
the field it reads. The word pairing of the propagation witness cannot say so
(`self` and a tuple index are not words to it), so a test that pinned the whole
result left the method `weakly_exposed` or `propagation_unknown`. The edge from
the owner's tail to its return is settled when all of these hold:

- every line of the owner is added, and the probe is the owner's whole tail;
- the body is that one tail, built only from field reads, plain names,
  literals, parentheses, `&`, `*`, `!`, `-`, and arithmetic operators, with at
  least one field read. A statement, call, macro, block, cast, index, `?`,
  `&&`, `||`, comparison (one pinned `bool` cannot place its boundary),
  assignment, `async` owner or missing return type refuses;
- no file of the diff removes a function of the owner's name or a `deref`, no
  indexed trait declares or implements a function of the owner's name, and no
  indexed `Deref` names the owner's type, because such a function may have
  answered the test's call before the diff;
- no `cfg` twin or `#[path]` module may stand in for the owner. This refuses
  only the new edge; a witness another reader completes is kept;
- this spec's owner pin admits some assertion of a related test. It reads an
  equality on the whole result of a call of this owner, so
  `item.name().len()`, which pins one property of the field, and a call of
  another type's method of that name do not count, whatever else the test
  calls.

Only that edge is settled. Whether a test tells the value apart stays with the
existing readers of its assertion, so a dropped result, `assert_ne!` and a
comparison of the call with itself keep the reading they had.

#22217 extends the owner pin for these added getters: a same-named local
binding of the call result or of the expected literal; a comparison with the
receiver's field; UFCS; `Some(..)` or tuple wrappers; a receiver a test-local
`fn` returns; and a dereferenced string result (`*item.name()` beside `*"ab"`).
Still not read: a receiver literal whose fields hold a method call
(`Item { name: "ab".to_string() }.name()`, #22029), a function item
(`let f = Item::name;`), partial checks such as `.len()` on the result, a
comparison of the call with itself, UFCS compared with a method call, a
homonym method on another type, a `mut` or reassigned namesake local, an
expected local that is not a plain literal, a shadowed crate helper, and
deref peeling on owners that do not declare `-> &str`.

A name that something else answered before the diff is not always seen: a trait
of a dependency, or in draft mode of another workspace package; a function a
macro, an attribute macro or an `include!`d file supplies; a derived `Deref`,
or one written for an alias of the type; an `impl` whose header the diff points
at another type while its `fn` line stays; or a re-export the new function
shadows. A test of such a name can
pass on both versions and is credited, as it already is for a new method that
computes its value (`self.size * 2`). This is a recorded limit.

A changed getter is outside this rule. Its old field may hold the pinned value
too (`self.cap` to `self.size` at `Item { size: 5, cap: 5 }`), and telling the
two apart needs a reading of the receiver. The rows are in
`crates/ripr/tests/added_field_read_owner.rs`.

#### New functions in new files (#22220)

A function in a new file comes with a new `mod item;` line on its module chain.
The gate decision (#15104) counts any touched declaration as one that may have
swapped the owner, which left a new constant, bare name or field read
`propagation_unknown` although its test pinned the result. The classifier asks
`diff::added_owner_may_be_swapped` instead, which does not count an added
out-of-line `mod name;` that carries no attribute, when:

- the diff adds every line of the owner, and no removed `fn` line had its name
  or the name `deref`;
- the index holds no other function a call of the owner may have named: another
  free function of its name, or for a method another of its name on a type of
  the same name, or a `deref` of that type. A re-export, a glob, a macro or an
  `include!` may have put such a function where the new module stands, and a
  test that pins the shared value then passes on both versions. A test named
  after the function it tests does not count.

It still counts a declaration with any attribute (`cfg`, `path`, `allow`), one
under an inline module header or a file attribute the diff touches, a new
declaration on a module path with a name that a removed module declaration,
inline or not, or a removed `use` spells, and any new declaration when the diff removes a line
of a macro call or `include!` at item position. A changed function under a new declaration
keeps the wider question.

Not seen: something of the same value that answered the test's call before the
diff and that the index does not hold under the owner's name. That is a
function of a dependency (in draft mode also of another workspace package), of
a file discovery skips (`src/generated.rs`, `// @generated`) or of a macro
body, one re-exported from another name (`use old as seven`), a `const` or
`static` that holds a function, a method on a type that was renamed on import,
or a method reached through a derived `Deref`. A new function in an existing
file has the same limit. This is a recorded limit. The rows are in
`crates/ripr/tests/added_module_owner.rs`.

## Required Evidence

- Rule 7 (#6482): in the RIPR-SPEC-0219 verdict corpus, `grid-arith-helper`
  and `grid-returns-helper` move from a false actionable gap
  (`weakly_exposed`) to `credited` (`exposed`). With RIPR-SPEC-0186's
  borrowed-assertion pairing, `grid-boundary-helper`, `grid-early-helper` and
  `grid-bool-helper` move the same way. No case gains a false `exposed`
  verdict and no other row changes. The other helper cells stay below
  `exposed` for the causes their inline `-exact` twins share: an `&&` tail
  owner pin (`grid-equality-helper`, credited since #7969), a changed arm
  pattern that selection never credited (`grid-match-helper`, credited since
  RIPR-SPEC-0229 decision 5, #7981), and the iterator-closure and `?`
  operand shapes (`grid-iter-helper`, `grid-try-helper`).
- The bytes 7930d93 replay moves both `return_value` findings
  (`try_get_int`, `try_get_int_le`) from `weakly_exposed` to `exposed`, and
  the commit's `Err(TryGetError { .. })` assertion is not the confirming
  oracle.
- A fixture pins the bytes shape (`fixtures/owner_return_pin_trait_method`).
- A fixture pins each trap as non-exposed
  (`fixtures/owner_return_pin_identity_traps`): the associated-versus-free
  bare call, the overridden trait default, the early-exit input, and the
  test-local binding of the owner's name.
- A fixture pins a test-module same-name shadow as non-exposed
  (`fixtures/owner_return_pin_test_module_shadow`, #6905): the test's own
  `Window` with a derived `Clone` runs instead of the changed owner, so the
  clone field stays `weakly_exposed` with its struct-field gap.
- A fixture pins an out-of-line parent-module same-name shadow as
  non-exposed (`fixtures/owner_return_pin_out_of_line_test_module_shadow`,
  #6950): the nested child test binds the parent module's own `Window`,
  so the pin is refused and the relation stays name-only
  (`weak_token_substring`).
- Nested autodiscovered binary roots (#6916): `src/bin/NAME/main.rs` is a
  recognized target root and manifest-established binary boundary, so a nested
  binary's `#[macro_use] extern crate` site no longer refuses unrelated library
  integration tests; pinned by
  `a_nested_src_bin_main_target_does_not_reach_integration_tests` and
  `binary_macro_boundaries_require_manifest_authority` (`src/bin/tool/main.rs`).
- A fixture pins a single-file raw-identifier rename as non-exposed
  (`fixtures/owner_return_pin_single_file_raw_rename_shadow`, #7067):
  the test binds the renamed item through the plain spelling, so the
  pin is refused and the relation stays name-only
  (`weak_token_substring`).
- Unit tests pin every gate with a positive and a discriminating negative.
- Twenty matched fixtures keep effective and ineffective tests separate:
  - `owner_return_pin_direct`, `_called_closure`, `_token_direct`, and
    `_token_called_closure` retain `exposed`; correct libraries pass one test,
    and deliberately wrong `input * 2` libraries fail with actual 8 versus
    expected 12.
  - `_uncalled_closure`, `_shadowed_assertion`, `_expired_closure_binding`,
    `_deferred_closure_binding`, `_macro_operand_return`, `_macro_return`,
    `_if_false`, `_unpolled_async`, and `_token_overlap` pass even the wrong
    library. They retain related-test provenance without an oracle and read
    `reachable_unrevealed`, Observe `no`, Discriminate `no`, strength `none`.
  - `_unknown_singleton`, `_nested_test`, `_cfg_false_module`, `_cfg_false_file`,
    `_cfg_attr_module`, and `_out_of_line_cfg` pin review findings from #5020:
    admission cannot manufacture a singleton match or use an uncollected test.
    Each keeps one collected runtime test and passes either library, while
    the static finding is No/No/None `reachable_unrevealed`.
  - `_no_assertion` is the removal control and keeps that same class/stage
    outcome without the context-refusal diagnostic.
- `cargo test -p ripr --test owner_pin_execution` compiles both library
  variants and each actual fixture test before comparing runtime outcomes.
  All twenty cells are in the RIPR-SPEC-0108 honesty corpus. Additional
  public-API mixed-oracle tests reject confirmation/strength borrowed from
  refused assertions and preserve valid direct evidence in either order.
- The initial narrow repair left refused assertions `weakly_exposed` with
  Observe `yes`, confidence 0.92 and advice to replace broad assertions. The
  `_token_overlap` control additionally remained falsely `exposed` through
  generic token matching. This is why admission precedes all oracle credit.
  The corrected negative cells use the unchanged confidence algorithm:
  three `yes` stages plus two `no` stages and the existing unrevealed-class
  adjustment produce 0.79: `3 * 0.20 + 2 * 0.02 + 0.15`. Medium/High stage
  confidence leaves the RIPR-SPEC-0109 ceiling at 1.0. This is an advisory
  confidence signal for the static result, not a
  probability, protection percentage or runtime-adequacy claim. Reach,
  infection and propagation keep their existing static authorities.
- Human/JSON/agent findings disclose `rust_assertion_context_unestablished`
  and ask to establish execution and macro binding, rather than prescribe
  another equality assertion. No runtime outcome is imported into the
  production classifier. Agent context has no top-level scalar confidence
  field; its gap witness carries `confidence.value: 0.79` with
  `confidence.basis: static_only`, alongside the same No/No stages,
  zero-oracle relation and guidance. Exposed controls have no gap witness.
- Each refusal is disclosed with the first gate that failed: an `assertion
  not credited:` evidence entry and a human `Not credited:` line name the
  test, the assertion's file and line, and the blocker (a `for`/`while`/`if`
  construct, a test attribute such as `#[cfg(..)]`, an opaque `name!` call,
  an `async` test, or the file and line of the macro binding). A refused
  context does not also claim that no assertion or oracle was detected. The
  disclosure is computed after admission and never changes what is credited.
  When an include makes placement unavailable and a private, unscoped glob
  outside the assertion's own file therefore cannot be confined, the blocker
  says so and names the first workspace-reaching include expression, location
  and reason code; an inert include or a separate placement failure is not
  blamed. A glob in the assertion's own file keeps its direct macro-binding
  explanation, and so does a glob whose ambiguity does not depend on
  placement: a public glob is unconfined by construction, a scoped import is
  confined lexically, a glob whose own module composition did not resolve has
  a separate cause, another disabling input (a file that does not parse
  and may mount another one, an unknown
  `#[path]` target or an unseen unindexed member) keeps placement off without
  the include, a glob in a file an unindexed member mounts stays unplaced
  without it, and a glob that reaches the assertion from an ancestor module
  or along the module chain is ambiguous with placement on
  (`the_refusal_names_the_include_that_makes_placement_unavailable`,
  `a_public_glob_keeps_its_direct_explanation_with_an_include_present`,
  `a_separate_placement_failure_keeps_the_direct_glob_explanation`,
  `a_glob_reaching_from_an_ancestor_keeps_its_direct_explanation`).
  A refused assertion whose text calls the changed owner is named first.
  Only that one earns the next step that calls the refusal a possible static
  limit to confirm with a real mutation run; a refused assertion that does
  not call the owner (an `Ok`-arm `assert_eq!` beside an error-path change,
  or `if flag { assert_eq!(1, 1) }`) could not observe the change even if
  credited, so the next step stays the generic one.
- Macro-binding ambiguity is scoped to what can bind the name. Any
  mention of a trusted name in another macro's arguments stays ambiguous,
  a plain `assert_eq!(..)` included: to that macro it is only tokens, and
  `define!(assert_eq!(mod tests;))` can emit `macro_rules! assert_eq`
  together with the module whose tests then compile against it. An audited
  pass-through wrapper (`proptest!`, `serde_json::json!`) keeps the site but
  confines it to the call's own text (RIPR-SPEC-0369, #14116). A trusted
  name with a binding site makes that name's own calls opaque in turn, but
  only where the site binds (#16053): a site scoped to a function body or
  block makes calls inside that span opaque, not the name's calls elsewhere
  in the file, except calls in a `macro_rules!` transcriber, which run
  wherever the macro is invoked and so read every binding of the name. A
  confined pass-through mention makes none opaque. The other
  exception is a call to a wrapper that cannot bind a name at all (#6648):
  an unqualified call to a `macro_rules!` this file defines exactly once,
  without an attribute and never names in a `use`. The definition sits at
  file level, or in an inline module whose textual scope can be bounded and
  contains the call, and ends before the call. Neither the definition nor
  the call's arguments hold a binding word (`macro_rules`, `macro`, `use`,
  `extern`, `mod`, `include`, `macro_use`, `macro_export`,
  `no_implicit_prelude`) or an attribute other than a built-in test, lint,
  `cfg` or `doc` attribute. The definition captures no `tt` fragment (the
  only fragment that can lift a lone `!` or `#` out of the arguments and
  splice it after another name), and the arguments hold a `!` only as a bare
  trusted `name!` (a unary `!` fails closed, since a `tt` fragment or a
  repetition can splice it after a name). The definition's body holds a `!`
  only after a plain literal name that is a trusted name or the wrapper
  itself (#14761): such a call resolves as the same call passed in the
  arguments would, and a recursive call re-enters the same definition. A
  `!` after a fragment (`$m!`), a path (`std::assert!`) or any other name
  fails closed. No module item sits between the definition and the call,
  and every macro call there outside a block is another such call of the
  same wrapper (even a trusted name may be a local macro there), so nothing
  can bring in a shadowing definition. A call inside a block that does not
  also hold the wrapper call, such as a
  plain test function's `assert_eq!`, defines nothing outside that block,
  and the textual definition takes precedence over a `#[macro_export]`
  copy it might emit. Attribute proc
  macros elsewhere in the file stay invisible, as for every other site.
  `macro_use` or `no_implicit_prelude` anywhere in a non-trusted macro's
  arguments makes every trusted name ambiguous (stricter than the same
  attribute written on an item, which a resolved module can admit). The one
  exception (#5993) is `#[macro_use] mod NAME;` written directly in the
  branches of `cfg_if::cfg_if! { if #[cfg(..)] { .. } else { .. } }`, where
  `cfg_if` is a manifest-verified registry crate no module, alias or
  workspace package takes the name of: that is the same item written
  directly, admitted when `NAME.rs` or `NAME/mod.rs` beside the declaring
  crate-root or `mod.rs` file is indexed; a crate root is `src/lib.rs`,
  `src/main.rs` or `src/bin/NAME/main.rs`, so a non-root `lib.rs` or
  `main.rs` (for example `src/util/lib.rs` declared by `mod lib;`, whose
  children live under `lib/`) stays ambiguous. The `cfg_if!` call must sit at
  the declaring file's top level (inside an inline module the file is
  `inner/NAME.rs`, which stays ambiguous), and a file with a glob `use`, a
  `use` naming `cfg_if`, an `include!`, or any item-position macro invocation
  other than a `cfg_if::cfg_if!` block that never names `cfg_if` stays
  ambiguous because any of them could bind `cfg_if` to something else (a user
  `macro_rules!` can expand to `use ..::cfg_if;` or `mod cfg_if` that exist
  only as token trees). An `extern crate`, an inline module
  body, a `#[path]` or other attribute on the item, a bare `cfg_if!`, any
  `no_implicit_prelude`, and a mention of the assertion in the arguments stay
  ambiguous. A
  `macro_rules!` confined to an inline module or function body (no
  `#[macro_use]` on any enclosing module, no out-of-line child module)
  refuses only tests inside that item; a glob import from a workspace member
  crate with indexed files is workspace-owned.
- A `macro_rules!` or `macro` body is only tokens to the parser, so the
  items its expansion emits are read from its binding positions (#5991):
  each rule's matcher matches the invocation and emits nothing, so the
  binding positions are the transcriber's, and a literal
  `use other::assert_eq;` in a matcher binds nothing. `macro_rules! name`,
  `macro name`, and a `use` whose last segment or rename target is the name
  make that trusted name ambiguous wherever the macro may expand.
  `macro_use`, `no_implicit_prelude`, or a glob `use` not rooted at `crate`,
  `self`, `super` or `$crate` in a body makes every trusted name ambiguous.
  A body that binds a name its caller passes in (`macro_rules! $n`,
  `macro $n`, `use x::$n`, `use $n;`) does too, when the macro's own name is
  trusted: calls of a trusted name are never read for the names they pass,
  while an untrusted call's arguments already record them. A rename target
  (`use $n as x`) and a fragment before `::` bind the name they qualify, not
  the fragment. Either kind of site is crate-local only when neither the
  macro nor its body is exported, so a private macro's glob body binds only
  its own target root, as a direct glob there would. A helper body that only
  calls `assert_eq!` or holds `use super::*;` binds nothing.
- A crate-local binding reaches only tests compiled in the same crate. A
  site is crate-local when it cannot leave the crate whose module tree holds
  its file: a private `use` or glob, `#[macro_use] extern crate`,
  `#![no_implicit_prelude]`, or a `macro_rules!` without `#[macro_export]`
  (a `macro` 2.0 item without visibility). Its crate is the root reached
  through resolved module edges, recognized only when that root is a Cargo
  autodiscovered target (`src/lib.rs`, `src/main.rs`, `src/bin/*.rs`,
  `src/bin/NAME/main.rs`, and `tests/*.rs`, `benches/*.rs`, `examples/*.rs`,
  their multi-file `tests/NAME/main.rs` forms (#15327) and `build.rs`
  beside an indexed `src/`) or a root the nearest package
  manifest names: a `[lib] path`, or an explicit `[[test]]`, `[[bin]]`,
  `[[example]]` or `[[bench]]` `path` (#7128). So a test in
  `[[test]] path = "it/pin.rs"` is its own crate root and its exact
  assertion on a crate-qualified owner call is credited like the same test
  under `tests/`; the same file with no declaring target is an orphan no
  crate is known to compile and stays unrecognized (tests
  `a_declared_test_target_outside_tests_dir_pins_like_an_autodiscovered_one`,
  `an_undeclared_file_outside_the_layout_stays_unplaced`).
  `no_implicit_prelude` reaches less than its crate: the module that carries it
  and every module below, with or without a glob on the way, as long as the
  file's own `mod` declarations resolve (#23308,
  `a_test_outside_the_module_keeps_its_credit`,
  `a_test_in_the_module_or_below_it_does_not`). humantime's
  `benches/datetime_format.rs`
  (`#[macro_use] extern crate bencher;`) no longer refuses the library's
  `tests/*.rs` assertions. Exported definitions, `pub` imports, sites in
  another macro's arguments, and any file or test whose
  root is not recognized stay workspace-wide. A file that does not parse,
  an unresolved `#[macro_use] mod` and an exported `pin!` or `proptest!` that
  replaces the audited one are charged to their own crate (#23182): another
  crate takes a macro from it only through an import or a
  `#[macro_use] extern crate` of its own, which reports its own site
  (`a_file_that_does_not_parse_keeps_the_doubt_in_its_crate`,
  `an_unread_module_and_an_own_pin_macro_stay_in_their_crate`). Such a file
  leaves the placement of every other file alone unless it spells a `mod name;`,
  an `include!` or a `#[path]`, whose target ripr then cannot place.
  Its crates are those of the files that declare it as a module, or its own when
  it is a target root; one that no module names stays workspace-wide.
  A narrowed run indexes a dependent's file that does not parse, so its crate is
  known there too. Workspace-wide
  too is any file another crate can also compile: an `include!` fragment or a module below one (a
  recorded include target, include edge, or include target as a module
  parent), a non-root file under a flat `tests/*.rs` root (a shared
  `tests/common/mod.rs` composes under its first owner only), and, while any
  `include!` in the workspace is unresolved (ambiguous, cfg-conflicting,
  capped, dynamic or unindexed), every file: an unresolved fragment and its
  module children otherwise look like a crate root of their own. #14116
  narrows that last clause to what the paste can reach. An `include!` of a
  literal path inside the repository, either inside an inline module or at
  file level with a target the index does not hold or that several files
  include, is read: an inert
  fragment (no out-of-line `mod`, no `include!`, no `#[path]`, so it compiles
  no further file) that the index holds as a file no crate claims is already
  scanned as a file any crate may compile, and one the index does not hold
  is read from disk with the same assertion-macro scan every indexed file
  gets. A fragment with no possible binding leaves placement on. One that
  may bind an assertion macro turns placement off only for the including
  crate when that crate is an integration test, bench or example root, which
  nothing can import (a `[lib] path` moved under `tests/` is a library and
  does not count), and its crate-local sites stay charged to that crate;
  inside a library or binary it keeps the workspace-wide refusal. A dynamic
  expression, a missing, unreadable or oversized target, a path that
  resolves outside the repository through a symlink, a fragment that
  mounts a file, and a fragment that is itself a module of some crate keep
  the workspace-wide refusal too. The fragment's items stay unread, so a
  test that reaches a fragment's function by import, glob or path is not
  taken for the owner's
  (`an_include_in_a_test_crate_leaves_the_librarys_tests_credited`,
  `a_read_inert_fragment_in_the_library_leaves_its_tests_credited`,
  `a_fragment_two_modules_include_is_judged_like_any_other`,
  `an_unread_mounting_or_binding_fragment_keeps_the_refusal`,
  `a_fragments_namesake_is_never_taken_for_the_owner`,
  `a_library_rooted_under_tests_is_not_an_unimportable_crate`,
  `a_fragment_symlinked_out_of_the_repository_is_not_read`,
  `the_glob_alone_and_an_unresolved_include_are_the_two_baselines`). The same
  holds while any `#[path]` is unresolvable (`cfg_attr`, non-literal), which
  records no module edge for its target. A withheld file in the
  dependent scope is routed by root only when its own path is a `src/lib.rs`,
  `src/main.rs`, `src/bin/*.rs`, or `src/bin/NAME/main.rs` root, so named
  mode matches the full closure; every other withheld site stays workspace-wide.
  Named dependent-scope admission must recover the same disable signals from
  withheld bytes: a withheld sibling that does not parse and may mount another
  file, and composition spelled through attribute-head comments or non-ASCII
  gap whitespace after `[`, so crate-root macro routing does not stay path-local
  when the full index refuses it (#6919). When a literal out-of-line module
  mount names a withheld root with crate-confined macro bindings, named scope
  retains that exact file, including another package's `src/lib.rs`. Its execution contexts
  govern its assertion bindings. A separate library with the same filename
  retains its own context. Raw `r#path` mounts participate in the same lookup.
  The admission scan also recognizes the leading `::`
  spelling accepted by the module attribute parser. This scope rule does
  not establish rustc acceptance of that spelling.
- `#[macro_use] extern crate x;` among an opaque item macro's arguments is a
  binding in that crate only, as it is outside a macro, when every
  `macro_use` there is a plain `#[macro_use]` on an `extern crate` (#21515).
  A `macro_use` on a module, a `cfg_attr` or selective spelling, and
  `no_implicit_prelude` keep the workspace-wide refusal, and the remaining
  arguments are judged as before
  (`a_wrapped_macro_use_extern_crate_stays_in_its_crate`,
  `a_wrapped_extern_crate_leaves_other_members_credited`).
- An opaque macro argument that spells a core-prelude assertion, or an unread
  `include!`, refuses only a test that may be compiled inside that expansion
  (#16197): rustc rejects the bare call anywhere else as ambiguous (E0659).
  A `#[macro_use]` in the arguments (`cfg_trace! { #[macro_use] mod trace; }`)
  is read the same way: rustc gives the same E0659 for what the expanded module
  or crate brings (#23181). `no_implicit_prelude` in the arguments lifts that
  rule and still reaches every test
  (`a_macro_use_in_macro_arguments_reaches_its_own_file_alone`).
  A test in another file is outside it when ordinary module declarations compile
  the file from a library root whose unit tests `cargo test` runs, or from a
  `tests/<name>.rs` or `tests/<name>/main.rs` root Cargo discovers and runs
  (#22563). A target the manifest switches off or does not discover, and a test
  in the macro call's own file, stay refused, and so does a test crate with
  `#[macro_use] extern crate` of the exporting crate, where rustc reports no
  ambiguity
  (`discovered_integration_test_keeps_credit_beside_another_files_expansion`,
  `integration_test_that_takes_the_holding_crates_macros_loses_credit`).
- A manifest-established binary context is also a containment boundary for
  exported bindings and opaque macro arguments (#10191). A binary cannot be
  imported by another crate, so `fuzz_target!` in a separate fuzz binary does
  not rebind an integration test's `assert_eq!`. Changed constructed fields
  use the same assertion-identity gate as whole returns, including whole-record
  equality and field reads. A local or imported shadow and an opaque in-scope
  expansion refuse credit and disclose the refusal; a qualified standard
  assertion retains credit despite a local bare-name shadow. A test may also call
  any other macro of the standard prelude by its path (`std::panic!`,
  `std::println!`): it reads like the bare name, unless the file binds `std` or
  `core` (#23513, `a_standard_macro_called_by_its_path_leaves_the_credit`). Every approved execution
  context must be a binary root, read from the selected manifest epoch:
  ordinary binary layouts or a literal `[[bin]] path`, including paths outside
  `src/`. Integration test, bench and example roots qualify the same way,
  whether automatic discovery or a literal `[[test]]`, `[[bench]]` or
  `[[example]]` `path` makes them roots: ripgrep turns `autotests` off and
  declares `tests/tests.rs`, so `rgtest!` in its module `tests/feature.rs`
  stays in that crate (#5940). A file also declared as any discovered package's library root,
  including a sibling package's `../` target path, does not qualify. The bounded
  manifest inventory and library paths use the selected source epoch; an
  incomplete inventory cannot establish binary-only ownership. The
  inventory walk fails closed: a symlink that may hide a manifest or alias a
  Rust file, or more than 200,000 walked entries, leaves it incomplete, so
  the exception degrades to the conservative refusal on such checkouts
  rather than crediting from a partial inventory. A symlink is inert for the
  inventory only when its canonical target lies inside the root, outside any
  `.git`, and one of two holds. It links a directory, and no listed manifest
  directory or Rust file lies at or below it (#17451: ripgrep's
  `HomebrewFormula -> pkg/brew`). Or it links a regular file, and neither the
  link nor the target is named `Cargo.toml` or `*.rs`, ASCII case ignored
  (#20685: rust-url's `url/LICENSE-MIT -> ../LICENSE-MIT`). The names matter
  because a file link's own name decides what Cargo reads through it
  (`sub/Cargo.toml -> ../tmpl/sub.toml` is a manifest). The same kind of file
  link does not stop the reading of a workspace member outside the index,
  which decides whether that member may compile an indexed file. A declared `[lib] path` whose `..` steps
  back out of a symlink leaves the library-root inventory incomplete, since
  its lexical spelling would name another file than the one Cargo opens. A composition (`#[path]`, `include!`)
  of a withheld binary from any admitted file, nested packages included,
  returns that binary's macros to workspace scope; quote-delimited
  segments are all read, so an unpaired quote cannot hide a composed name.
  A `cfg_attr` that says no `path` outside a string composes nothing
  (`#[cfg_attr(ci, serial)]`, #23263).
  Shared library/module contexts, unresolved includes,
  unknown paths, unparsed files and missing manifests keep the conservative
  refusal. The narrowed dependent-scope scan applies the same boundary only
  when the withheld file itself is that binary root. This exception does not
  establish positive owner-call identity for custom binary paths.
- A private file-level foreign glob (`use rayon::prelude::*;` with no
  visibility, outside any inline module or block) is visible only in its own
  module and the modules declared beneath it, so it reaches a test only when
  the test's file is the glob's file, or a file the glob's file declares,
  directly or through further `mod` edges. A single-parent glob chain may
  carry the import down across those edges; a qualified glob such as
  `use crate::*` or `use super::super::*` may skip intermediate files and
  keeps the refusal. Named assertion-macro imports, item-position macro calls,
  unknown attributes and unparsed files also retain the refusal (#13269).
  A private `use` is not inherited by a child module,
  so a crate-root `use colored::*;` does not refuse a descendant when ripr
  establishes that no import or expansion can carry it there. A glob in a
  sibling or unrelated file of the same crate no longer refuses the test.
  The confinement needs established composition on both ends: the glob's
  file has an execution context (so it
  is no `include!` fragment and nothing above it is unresolved), the test's
  file has one, and no `include!` or `#[path]` is unresolved anywhere in the
  workspace. Otherwise the glob keeps its crate-local reach above. `pub`
  globs, `#[macro_use]`, definitions, imports by name, globs in a macro body
  and withheld files are unchanged
  (`a_sibling_modules_private_glob_does_not_block_the_test`,
  `a_glob_in_the_tests_own_file_still_blocks_it`,
  `an_ancestor_glob_does_not_reach_a_descendant_with_no_glob_chain`,
  `an_ancestor_glob_still_blocks_a_descendant_a_glob_chain_can_reach`,
  `a_deep_glob_can_skip_an_intermediate_module`,
  `a_named_import_in_an_inline_module_can_reach_an_out_of_line_child`,
  `an_unknown_derive_may_emit_a_glob_into_an_intermediate_module`,
  `review_macro_use_can_shadow_builtin_derive_in_ancestor`,
  `a_glob_reaches_a_child_test_module_file_through_use_super`,
  `a_path_attribute_mount_is_a_module_of_its_declarer`,
  `an_include_fragment_glob_lands_in_its_includer_and_stays_workspace_wide`,
  `an_unresolved_include_anywhere_leaves_the_glob_workspace_wide`,
  `a_public_glob_is_not_confined`,
  `a_withheld_file_keeps_its_glob_workspace_wide`,
  `the_refusal_site_names_the_glob_only_for_tests_it_reaches`).
- `use pretty_assertions::assert_eq;` (or `assert_ne`) under its own name
  counts as the standard assertion only when the importing file's nearest
  `Cargo.toml` inside the analysis root declares `pretty_assertions` as a
  plain registry requirement (version, features, `optional`; through
  `[workspace.dependencies]` for `workspace = true`), the manifest names no
  `package.workspace`, no manifest between the file and the root has a
  `[patch]` entry for it (by key or `package =`) or any `[replace]`, and no
  `.cargo/config` there mentions it or sets `paths`, `[patch]`, `[source]`
  or `include`. A `package`, `path`, `git` or `registry` key binds the name
  to another package that Rust source cannot reveal, so the import then
  refuses with that reason. Limits: Cargo configuration outside the root
  (or found from another working directory) is not read, and a file
  compiled by a package other than its nearest manifest (a target `path`
  or `#[path]` from a sibling) is judged by the nearest manifest.
- `use expect_test::expect;` under its own name makes a bare `expect!`
  expect-test's on the same manifest terms as `pretty_assertions`
  (inline expect-test pins, #6578).
- Unchanged closures in a returned tail (#6578): in the RIPR-SPEC-0219
  verdict corpus, `lib-pretty-total-path-qualified` is `credited`; a change
  inside the closure, a value a closure captures through a `let`, and a
  changed `map_or` default stay unrevealed
  (`crates/ripr/tests/unchanged_closure_tail.rs`).

### Matched before/after observations

The initial fourteen fixture inputs were replayed on retained analyzer `e729ca15`,
the rejected narrow owner-pin-only candidate, and the shared-admission candidate.
Every run produced one complete `return_value` finding. Each exact test also ran
against the correct and deliberately wrong library; every correct-library test
passed. Runtime outcomes remain independent of the static verdict.

| Cases | Count | Old analyzer | Narrow pin-only candidate | Shared admission | Wrong-library runtime |
|---|---:|---|---|---|---|
| Direct and called closure, with/without token overlap | 4 | exposed, 1.00 | exposed, 1.00 | exposed, 1.00 | one failure per case |
| Deferred/conditional/binding/macro negative controls without overlap | 8 | exposed, 1.00 | weakly_exposed, 0.92 | reachable_unrevealed, 0.79 | one pass per case |
| Deferred closure with named-input token overlap | 1 | exposed, 1.00 | exposed, 1.00 | reachable_unrevealed, 0.79 | one pass |
| No-assertion removal control | 1 | reachable_unrevealed, 0.79 | reachable_unrevealed, 0.79 | reachable_unrevealed, 0.79 | one pass |

Six later review controls extend the matrix to twenty cases (forty compiled
library/test subjects). Against the first published #5020 head, the real
Unknown helper singleton reads `weakly_exposed` at 0.92, while the five
non-collectable-test shapes read `exposed` at 1.00. With the repaired admission,
all six read No/No/None `reachable_unrevealed` at 0.79. The singleton heuristic
uses the original test assertion count: removing credit must never create a
new matching signal for an unrelated survivor. The bot's initial `assert!(ready)`
example is a `RelationalCheck` and already family-matches; the separate-line
`assert_ready(true)` helper is the discriminating Unknown control.

The initial return-only slice changed five older guarded-result fixtures: conditional
bare equality rows lose standalone return-value oracle credit. The dedicated
`guarded_result_match` authority remains intact, including its positive control.
Four fixture class outcomes are unchanged; `guarded_result_match_swallowed`'s
return-value probe became unrevealed while its error-path probe initially stayed
weak. The #5027 extension now refuses the same conditional bare equalities as
standalone ErrorPath evidence, so both selected families are unrevealed.
Separate family-filtered honesty cases pin exactly one return-value finding
and exactly one error-path finding, preserving both distinct class contracts.
The original-cardinality repair also prevents an existing lexical
`let result = expect_response(..)` mock-expectation row from gaining a new
singleton match in `guarded_result_match_fail_closed`; other retained evidence
keeps its stages and class unchanged. This is bounded admission, not a claim
to resolve match-arm execution or every other oracle family's provenance.

### Shared error and predicate equality admission

The private execution/collectability/macro-binding witness also gates bare
`assert_eq!` evidence for `error_path` and `predicate` probes (#5027). This is
independent of the owner-return pin: error operands still use RIPR-SPEC-0106,
and predicate activation/boundary pairing retain their own semantic authorities.
Neither a valid error operand nor a boundary-valued call proves that an assertion
executes. Admission precedes matching, observation and oracle-strength selection
for all three named families; refusal preserves the original assertion count so
an unrelated Unknown helper cannot gain singleton credit.

An independent ordinary equality also remains eligible after a uniquely bound,
local empty macro. The syntax witness recognizes only one unannotated
`macro_rules!` declaration with the sole catch-all `($($name:tt)*) => {}` rule,
declared before the invocation in the same or an enclosing lexical module.
The existing workspace binding authority rejects competing definitions,
imports and opaque binding-producing calls. This is not a property-macro name
allowlist or a macro evaluator: other matchers, nonempty/returning expansions,
qualified, imported, shadowed and ambiguous bindings remain unsupported.
The same parser-backed local resolver also removes these empty invocations
from the shared call-fact view. Both call discovery and retained mixed-line
text exclude their arguments; a discarded 100/100 call cannot lend boundary
activation to a real far equality on the same line. Original function/file
source and AST coordinates remain intact. The far equality retains strong
oracle strength and Observe/Discriminate=yes, with weak infection and
`weakly_exposed`, just as when the empty invocation is removed. The real
boundary positive remains exposed and rejects the wrong implementation.
This does not govern arbitrary non-equality raw-oracle consumers or resolve
general macro expansion. The same closure, CFG, collection and statement-prefix
requirements still govern the independent equality. Calls after an assertion
receive no new prefix exception.

The repair changes extracted call facts, so predecessor facts are not
interchangeable. Persisted file-fact/classified keys retain their existing
build identity: an e290 predecessor uses a distinct producer from the repaired
commit even when generations remain file facts 1.18/full 1.29/compact and
sharded 0.35. Favorable predecessor self-hit, repaired-producer refusal and
current reuse are separate controls; no cross-build cache bypass is inferred.

Fourteen family fixtures pair direct and invoked-closure positives with uncalled,
false-branch, macro-shadowed and no-assertion controls. Each family also has an
unconditional owner call before an uncalled assertion: real reach alone cannot
create an observer. Public-API tests compile the correct and deliberately wrong
version of each fixture and require exactly one executed test per subject.
The four effective tests fail against the wrong implementation; the ten
ineffective/removal tests pass it. These independent runtime outcomes calibrate
the fixtures only and are not imported into production classification.

The eight ineffective assertion cells and two removal cells require
`reachable_unrevealed`, Observe `no`, Discriminate `no` and oracle strength `none`.
Four positive cells retain `exposed` and strong exact-value evidence. Mixed
strong/weak/refused assertions are checked in both orders; a refused exact
assertion cannot lend strength to an admitted weak oracle or turn an Unknown
helper into a singleton. Ten related tests exercise the eight-row JSON projection
cap without crowding out admitted evidence. All cells are independently guarded
by family-selected RIPR-SPEC-0108 corpus assertions.

A separate ninety-subject compiled matrix covers all three admitted families:
a direct assertion before/after a root return, a bound closure invoked before/after
a root return, a closure that returns before its assertion, and unrelated ordinary
or CFG-disabled nested helpers before direct/invoked assertions, and unrelated
`async`/`async move` return contexts. Effective direct
and invoked positives are admitted; prior outer returns and closure escapes are
refused. The statement-prefix query retains
all macro, CFG, collection and closure-escape gates; it does not evaluate arbitrary
branch conditions. The existing Result harness retains its earlier strong equality
and its class/confidence; a possible return still refuses a later equality.
Only returns owned by the collected function enter its statement-prefix boundary.
A return in an unrelated async block belongs to that future, even before it is
polled; it cannot hide a later executed outer assertion. Assertions inside an
unpolled future remain refused, and an actual outer return still defeats a later
assertion. This is return-scope information, not an async-harness execution claim.
An ordinary or CFG-disabled nested helper's return cannot escape the outer test;
direct and invoked-closure positives remain admitted with either helper present.
This does not admit an assertion inside an uncalled nested helper, and the earlier
closure-return refusal remains unchanged.
The ReturnValue helper controls use the existing token-direct assertion shape;
the separate owner-return pin still conservatively refuses a test body containing
multiple function declarations. Execution admission does not broaden that binding
proof or turn it into an exact owner-return pin.

The full scan also exposes a deliberate usefulness tradeoff: the existing real
`#[tokio::test]` fixture catches an inverted predicate at runtime, but the bounded
query cannot establish its macro binding and async polling path. It retains owner
and test discovery and `propagation_unknown`, while oracle strength becomes None
and advisory confidence moves 0.66 to 0.43. Its 100/50 input still cannot distinguish
`>` from `>=`; that activation limitation is separate. #5040 owns producer-backed
async-harness execution provenance and the real positive/removal controls. No
Tokio-name exception or claim that the actual test is ineffective is made here.

The same existing human/JSON/context projections explain a refused invocation
and keep confidence advisory and `static_only`. This change does not assert
that all oracle families, assertion macros or arbitrary Rust control flow have
execution provenance.

### Admission consumers and cross-test pairing

Predicate boundary pairing consumes the exact same admission callback as reveal.
A false-branch, uncalled-closure or unpolled-future boundary equality cannot regain
credit after reveal refuses it by borrowing a strong far-input oracle. Matched
same-test and separate-test layouts retain that far oracle's strong evidence and
Observe=yes, while Discriminate stays weak with `same_test_pairing_missing`.
Direct and invoked boundary positives remain exposed. Twelve paired layouts
compile correct/wrong implementations and execute exactly one or two tests per
program, rather than treating a zero-subject or compile failure as a control.
The summary describes an absent admitted boundary-call discriminator without
falsely claiming that every failure involves different tests.

The covered route is Rust diff classification. Its consumer inventory is:

| Consumer | Authority and boundary |
| --- | --- |
| `OwnerPinSyntax` / `OwnerReturnPin` | One parser-backed admission decision; owner-return binding remains a separate narrower proof. |
| `classify/reveal.rs` | Filters before kind, strength, token matching, observation and owner-pin credit. Original assertion cardinality remains separate and unchanged. |
| `classify/boundary_pairing.rs` | Uses the same callback before strength or boundary-subject pairing; raw refused assertions cannot restore exposure. |
| `classifier/evidence.rs` / `classify/decision.rs` | Compose admitted stages; the tuple-specific witness is MatchArm-only and outside these covered families. |
| `classifier/finding.rs` | Strong sink guidance starts from the already-filtered `evidence.related_tests`, not raw assertions. |
| `classify/activation.rs` / `classify/related_tests.rs` | Raw source value/missing-fact and relationship scans remain their own static authorities. They are not oracle admission or runtime execution proof and cannot bypass the final admitted pairing requirement. |
| `test_grip_evidence.rs` | Effect-family collection seams (`SideEffect`/`CallPresence`) with a direct collection mutation receiver pass through `admits_effect_assertion` before contradiction, discrimination and oracle-strength selection. Other repository-grip paths retain separate raw-oracle consumers; no general repository-grip execution parity is claimed, and #4793 owns the shared-witness migration. |

The `observed_values` field retains lexical and bounded statically derived
source facts independently of oracle admission, including enum tokens in
refused assertions. Its historical name and structured fields remain stable;
it does not establish execution or observation. Human and JSON evidence paths
share neutral `source ... value` wording, including source-value cap disclosure.
Direct/invoked error oracles retain strong observation, while uncalled, disabled
or shadowed assertions retain source facts without contradicting Observe=no.
This presentation repair changes no class, stage, score or admission decision.

The two executed bypasses, family dispatch before reveal and raw boundary pairing
after reveal, motivate an admitted-oracle iteration contract under #4793. That
follow-up must carry original cardinality separately and preserve source facts
for diagnosis; it must not introduce another execution checker or globally erase
assertions. This repair shares the existing callback without that larger migration.

## Non-Goals

- Rule 7 follows one hop into one same-module check helper. Helpers of
  helpers, helpers called in a closure or in a loop other than over a
  non-empty array, cross-module and cross-file helpers, generic helpers
  and helpers with a `return` or a `?` the test does not propagate keep
  the rule-1 refusal. A helper's arguments are its parameters, whose values stay
  unresolved (RIPR-SPEC-0229); rule 7 establishes execution and call identity
  only. The one exception is a short-circuit tail (#7969), whose run check
  reads the plain literal a test passes at each eager helper call; it
  resolves no other helper value.

- Shared admission covers Rust `return_value`, `error_path` and `predicate`
  evidence from bare `assert_eq!` invocations, a bool owner's `assert!` and
  the lone-equality forms above, and from `assert_eq!` qualified through a
  drop-in assertion crate (`std`, `core`, `pretty_assertions`,
  `similar_asserts`; RIPR-SPEC-0231). The pin itself matches the bare
  spelling and the `std`/`core`-rooted one (rule 1), so another qualified
  drop-in `assert_eq!` is refused here and its row reads
  `assertion_not_credited`. Other qualified assertion macros, other
  oracle kinds/families and general control-flow or macro resolution retain
  their existing authorities; this is not a general execution-proof system.

- Name resolution or type inference. The receiver typing reads a binding's
  syntax only; a receiver returned by an arbitrary function call stays
  unestablished.
- Methods generated by derive or attribute macros, and `macro_rules!`
  bodies that build the name from fragments (`paste!`), are invisible; they
  are documented residuals.
- A trait from outside the workspace that is also in scope and also names
  the method is not detected.
- Trait-qualified calls (`Trait::name(&mut recv, ..)`) and type-qualified
  method calls do not pin yet; module paths do (#6974), and so does
  `T::name(..)` for an inherent associated function directly imported
  from the owner's library (#6617).
- A path call relies on the name's workspace uniqueness. Items that a
  procedural or foreign macro generates are invisible to it, as they are
  to the bare call.
- A helper function the changed tail calls may itself ignore an argument
  on some inputs; the tail gate reads the tail's own syntax only.
- Opaque macro expansion can synthesize a binding from fragments without a
  visible `assert_eq` token. Such generated identities are not resolved by
  this bounded source query; no compiler-equivalent macro identity is claimed.
- No runtime claim: `exposed` stays a static reading. The matched compiled
  controls are independent evidence for the fixture contract only.

- Short-circuit tails (#7969): `grid-equality-helper` moves from a false
  actionable gap to `credited`. In the `authored-spec0197-short-circuit`
  subject, `short-circuit-band-table` (`open && 3 <= level` over a table
  whose `(3, true)` row runs both operands) stays `credited` (it already
  read `exposed` through table boundary pairing; the pin must not undo it), and
  `trap-short-circuit-skipped-operand` (`x == 0 && 0 == y` pinned only
  with `x != 0`) stays a gap. No other row changes.
- Short-circuit tail propagation (#8037): `grid-equality-table`
  (`day % 7 == 6 || day % 7 == 0` over a table whose rows 0, 1 and 5 run
  both operands) moves from a false actionable gap to `credited`. No other
  row changes.

## Acceptance Examples

1. Given a trait default `try_get_int` whose changed tail is
   `Ok(sign_extend(self.try_get_uint(nbytes)?, nbytes))`, an
   `impl Buf for &[u8]`, and a test importing `Buf` that binds
   `let mut a = &[0xff, 0xff, 0xff][..];` and asserts
   `assert_eq!(a.try_get_int(3), Ok(-1))`, when `ripr check` runs, then the
   finding reads `exposed`.
2. Given the same owner and a test asserting only
   `assert_eq!(short.try_get_int(4), Err(TryGetError { .. }))`, the finding
   stays below `exposed`.
3. Given `impl Codec { fn decode(input: u32) -> u32 }` and a free
   `fn decode`, a test asserting `assert_eq!(decode(8), 9)` does not confirm
   a change to `Codec::decode`.
4. Given `fn check(x: u32) -> Result<u32, String> { Ok(x + 0) }` changed
   from `Ok(x)` and a test asserting `assert!(matches!(check(5), Ok(5)))`,
   the finding reads `exposed`; `Ok(_)`, `Ok(1..=5)`, `Ok(5) | Ok(6)` and a
   guarded pattern stay below `exposed`.
5. Given `fn lookup(k: u32) -> Option<u32>` whose changed early
   `return Some(1 + 2);` sits beside a `None` tail and a test asserting
   `assert!(matches!(lookup(1), Some(x @ 3)))`, the finding reads `exposed`;
   `assert_eq!(lookup(2), None)` alone stays below `exposed`.
6. Given `impl Gauge { fn reading() -> u32 }` in `meter` and a free
   `fn reading` in `spare`, a `panel` integration test with
   `use meter::Gauge;` asserting `assert_eq!(Gauge::reading(), 42)` confirms
   a change to `Gauge::reading`; the same test through `use meter::Gauge as
   Knob;`, `use meter::*;` or `use spare::Gauge;` does not (#6617).
7. Given `fn both_zero(x: i32, y: i32) -> bool { x == 0 && 0 == y }`
   changed from `y == 0` and a test asserting only
   `assert_eq!(both_zero(1, 0), false)` and `assert_eq!(both_zero(2, 0), false)`,
   the finding stays below `exposed`: no pinned call evaluates `0 == y`.
8. Given `fn in_band(level: u8, open: bool) -> bool { open && 3 <= level }`
   changed from `level >= 3` and a test asserting
   `assert_eq!(in_band(level, open), want)` over the table
   `[(3, true, true), (2, true, false), (5, false, false)]`, the finding
   reads `exposed`: the `(3, true)` row evaluates both operands.
9. Given a trait default `next_word` and `impl Reader for Fixed` overriding
   it, a test asserting `assert_eq!(reader.next_word(), 7)` on a `Fixed`
   receiver does not confirm a change to the default.
10. Given `fn over(qty: u32) -> bool { qty >= 10 }` changed from
    `qty > 10` and a test running
    `[(10, true), (9, false)].iter().for_each(|(q, e)| assert_eq!(over(*q), *e));`
    (or `.into_iter()` with `over(q)`), the finding reads `exposed`, as the
    equivalent `for` table does (#14215): the closure runs once per row of a
    non-empty literal array. The same closure after `filter`, `take` or
    `skip`, over an empty array, over a non-literal iterable or a row
    computed by a call, or holding a nested closure, `return`, `?`, `break`
    or `continue` (also inside an assertion macro) stays below `exposed`.
    A closure bound once with `let check = |q: u32, e: bool| assert_eq!(over(q), e);`
    and called only as top-level statements with one scalar literal per
    parameter (`check(10, true); check(9, false);`) reads the same, as each
    call is a row of a table over the closure's parameters, like the helper
    `fn` called that way. The closure stays below `exposed` when it is never
    called; when a call sits in an `if`, `match` or loop, after an earlier
    return, or has a non-literal argument or the wrong argument count; when
    its name is used other than as a call (passed away, aliased, returned,
    rebound or shadowed) or it is bound `mut`; when it captures a local
    binding, takes a pattern parameter, declares a return type (`|q| -> bool {..}`),
    is bound with a type annotation or attribute, is called as a tail
    expression without `;`, is called with a `char`, byte or string cell
    (only number and `bool` literals are rows), holds a `loop` or `while`
    (which may never end once `break` is refused), holds any binding of its own (a `let`, `for`,
    `match` arm, `use`, item or nested closure, which may shadow a parameter
    or the owner, as in `{ let q = 3; assert_eq!(over(q), e) }` or
    `{ use other::over; .. }`; also inside an assertion macro), holds an
    `as` cast or uses a parameter other than as a whole call or macro
    argument, which hides the value the owner receives (`over(q as u32)`,
    `over(-q)`, `over(*&q)`, `assert!(over(q) == e)`), calls any function
    besides the one owner call or any macro outside `assert!`,
    `assert_eq!`, `assert_ne!` and `matches!` (a renamed
    `std::process::exit` or a helper, also called through an expression
    such as `(finish)(q)`, may end the test before the later rows), carries an attribute on a parameter or an argument (`#[cfg]` can
    shift which cell reaches which parameter),
    holds a nested closure, a `return`,
    `?`, `break`, `continue` or a process exit (also inside an assertion
    macro); and when the rows do not reach the changed boundary.
11. Given `fn over(qty: u32) -> bool { qty >= 10 }` changed from
    `qty > 10`, none of these reads `exposed` (#19523): the rows
    `[(10, false), (11, true)]` run inside `{ use other::over; .. }` for an
    `other::over` of the old behavior, `assert_eq!(over(q) as u32 * 0, e)`
    over `[(10, 0), (9, 0)]` (also through `let r = over(q);` before
    `assert_eq!(r as u32 * 0, e)`, or `let r = over(q) as u32 * 0;` before
    `assert_eq!(r, e)`, with `e` a table cell), `finish(0);` before the pins
    for a `fn finish(_: u32) -> bool { std::process::exit(0) }` (also a
    helper that ends in `loop { exit }`, in an `if`/`else if`/`else` chain or
    in a `match` whose every path exits), a `panic!` between the pins, and
    `assert_eq!(over(-1i64 as u32), true)`. The plain table
    `[(10, true), (9, false)]`, plain pins on both sides of the boundary
    and a helper that does not exit before them stay `exposed`. Given
    `fn dbl(qty: u32) -> u32 { qty * 3 }` changed from `qty * 2`, the table
    `[(0, 0)]` stays below `exposed` and `[(2, 6)]` reads `exposed`; given
    `fn over2(a: u32, b: u32) -> bool { a >= 10 && b > 10 }` changed from
    `a > 10`, `assert_eq!(over2(10, 10), false)` stays below `exposed`
    because `b > 10` is false. Unrelated items in a nested block (`const K`
    in a `for` body, `use std::collections::HashMap;`, `use super::over;`),
    a helper whose only exit is on an error branch
    or follows a statement that can leave it (`if x > 5 { return; }`,
    `Err::<(), u32>(x)?;`, a `break` out of its loop), a helper with a path
    that does not exit, and a local variable named like an exiting helper do
    not withhold
    `exposed`, while a helper in the parent module reached by `use super::*`
    that exits at its top level does. A `10u8 as u32` row is read as `10`
    but, since #16114, pairs with no assertion. Also stays `exposed` (#19606):
    a string argument that says `as` (`over("sold as is")` for an owner
    returning `s.len() >= 10`). `over(("as", -1i64 as u32).1)`,
    `over(/* as */ -1i64 as u32)` and
    `over(/* a, " */ -1i64 as u32 /* " */)` stay below `exposed`.
    Also none of these reads `exposed` (#19595): a folded oracle through a
    crate-qualified owner call whose identity the shared call identity
    resolves (`crate::over(q) as u32 * 0`), through a folded `let` name inside
    a larger operand built from folded names and literals alone
    (`a + 0`, `a.min(5)`, `(a, 1)` after `let a = over(q) as u32 * 0;`, but
    `a + over(q) as u32` still reads the owner), through a chain of `let`
    aliases or folded values (read to a bounded depth), through a
    prefix-negated literal (`* -0.0`, `% -1`) or through a same-file
    `const ZERO: u32 = 0;` multiplier, or (#19988) a test-local zero
    (`let z = 0u32;` bound once and immutably, or a `const` declared in the
    test body, which shadows a same-named file constant) or an integer
    method of a cast to a primitive integer that answers one value for every
    receiver (`.wrapping_mul(0)` and its siblings, `.pow(0)` and its
    siblings, `.clamp(5, 5)` with one literal spelled twice, `.min(0)` on an
    unsigned cast, `.checked_shl(8)` on a `u8`), or a closed literal fold
    read as the constant it folds to (`* (1 - 1)`, a `let` or `const` bound
    to `1 - 1`, `.pow(1 - 1)`, `.clamp(1 - 1, 2 - 2)`; only integer literals
    joined by arithmetic, parentheses, negation and integer casts fold, with
    checked arithmetic, so a fold naming a value, dividing by zero or using
    a float keeps its reading; #19988); a helper whose exit sits inside a
    tuple, array, struct literal, cast, range or non-short-circuit operand
    (not an `[x; n]` repeat or the right side of `&&` / `||`), a helper
    whose exit sits in the part a construct evaluates first (the left side
    of `&&` / `||`, an `if` / `while` condition, an `if let` value, a
    `match` scrutinee or a `for` iterable; #19988), a helper that ends in
    `while true { exit }` or in a labeled `loop { exit }` (a `break` out of
    it is read first), `Some(1).map(f)` and `Ok(1).and_then(f)` for an
    exiting `f` (an iterator adaptor is lazy and is not read), an associated
    function `H::f()` of an inherent `impl`, a function of an inline module
    (`m::f()`, `m::outer()` through `m::inner()`, `m::outer()` through a
    nested module's `k::inner()`, `mm::f()` after `use m as mm;`), a helper
    imported by
    `use super::h::f` or `use m::f`, a function-pointer alias bound once by
    `let` (`let p = finish; p(0);`), and a bound always-`Err` value under `?`
    (`let r: Result<(), &str> = Err("x"); r?;`). An exiting method of a unit
    struct called by its type name at the test root (`S.finish()`) does not
    read `exposed` either, and neither does the same call on a value the
    test binds to that type before the call (`let s = S; s.finish();`,
    `let s: S = S;`, an alias of the bound name, or a borrow of the type
    name), while a unit struct's quiet method or another unit
    struct's method of the same name stays `exposed`, including on a value
    bound or re-bound to that other type (#19988). After a root
    `panic!`,
    `unreachable!`, an always-failing `?`, a process exit, a root `return` or
    a call of an exiting helper, the return-value family no longer credits a
    boundary literal pinned in an assertion that follows it, as the predicate
    family already did: the assertion's calls and literals are dropped from
    the facts the activation and infection stages read. A root plain or
    `unsafe` block whose own statements diverge (`{ std::process::exit(0); }`,
    `{ panic!("x"); }`, nested to any depth) and a root `let` whose
    initializer diverges (`let _x: u32 = std::process::exit(0);`) end the run
    like a root statement, and so does a root formatting, `vec!` or `dbg!`
    macro whose argument calls a process exit on a path that always runs
    (`println!("{}", ::std::process::exit(0));`,
    `let _v = vec![1u32, std::process::exit(0)];`; #19988). An assertion
    macro's message runs only when it fails and is not read this way, nor is
    a macro argument holding a `?`, `return`, `break`, closure, nested macro
    or `async` block; a block holding only quiet statements does not,
    and a `let` bound to a `todo!()` or `unimplemented!()` placeholder that a
    later statement reads keeps the unfilled-placeholder reading
    (RIPR-SPEC-0231). Pins inside a plain block before its exit still run. A
    free helper whose every path exits or calls itself again
    (`if n == 0 { exit(0) } else { halt(n - 1) }`) ends the run too, while a
    recursive helper with a path that returns or yields a value, an `impl`
    function calling a free function of its own name, and a call of a
    nested item that shadows the helper's name do not (#19988). A
    `?` or `return` inside a macro argument of a helper leaves it, so such a
    helper is no longer read as exiting, unless the outermost macro argument
    holds a closure-like token (`|`, `||`, `move`, `async`, `fn`, `static`)
    anywhere in it: a closure body's braces are a nested token tree the
    reading cannot tie to its closure, so every `?` and `return` in that whole
    argument is read as the closure's own (`vec![(|| { return 1; })()]`,
    `vec![async { return 1; }]`) and the helper stays exiting. Controls that stay `exposed`: a path call of a different module
    (`n::f()` next to an exiting `m::f`), an associated function that exits
    only on a branch, a function-pointer alias of a quiet helper, a labeled
    loop that breaks before its exit, `x && finish()` called with `false`, and
    a lazy iterator adaptor, a nested module's quiet function called next to
    an exiting sibling, a renamed module's quiet function, an exit right of
    a `&&` whose left side is false, and an exit in the body of a `for` over
    an empty slice or of a `while` whose condition is false (#19988).
    Residual limits that remain, each a missed refusal rather than a
    downgrade: the return-value family still credits a boundary literal
    pinned in an assertion that only a branch, a `match` arm, a loop or a
    closure may skip (`if cond { assert_eq!(over(10), true); }`), since
    whether it runs depends on a value ripr does not evaluate, and a literal
    on a `let` line after an unconditional exit (`let r = over(10);`) keeps
    its credit because only the assertion lines are dropped; a chain of more
    than eight `let` hops; a zero named by a constant that is not a
    same-file integer literal `const` (`const ZERO: f64 = 0.0`, a constant
    of another file, a `static`); a helper handed to any other value
    consumer (a bound `Option`, `map_or`, `unwrap_or_else`, `for_each`), a
    path through `self::`, `crate::` or `super::`, `Self::f()`, a trait or
    generic `impl`, a function-pointer alias held by a `const` or `static`
    or bound `mut`, a pointer chain of more than eight aliases, and a helper
    reached through a function of another scope that spells its callee by
    such a path are not followed. A local closure named like an exiting helper
    over-refuses, and so does an inner block's `use super::over;` under an
    outer block's rebinding item. Over-refusals, each a downgrade of a test that may
    discriminate: `assert_eq!(over(10), over(9) as u32 * 0 == 0)` loses its
    predicate reading because one operand folds away and the other is not
    read separately (the folded call's input stays in the same line's
    facts, so reading the operands apart would need per-call facts), and a
    float remainder by `1.0` of a value cast from an integer or `bool`
    (`over(q) as f64 % 1.0`) is read as keeping a fraction, since the cast
    does not show the owner's return type; the whole macro argument that
    holds any closure-like token, including a bitwise `|`, is read as not
    leaving; a helper whose `exit(..)` or call carries pins inside its own
    argument block (`exit({ assert_eq!(over(10), true); 0 })`) is read as
    exiting before them; and generic impls (`impl H<u8>` and `impl H<u16>`)
    share one `H::f` name, so a quiet one is read as exiting when the other
    exits. Rows whose argument takes one more step are read the same way
    (#20229). Given `fn cut(x: u32) -> u32 { x / 3 }` changed from `x / 2`,
    none of these reads `exposed`: `for x in [0, 1] { for _ in [0, 1, 2] {
    assert_eq!(cut(x), 0); } }` (an unlabeled `for _` over a non-empty
    array of literals binds nothing and runs at least once for every row),
    `for x in [0, 8] { assert_eq!(cut(x % 2), 0); }` (the column once,
    among plain decimal integers, parentheses and `+ - * / %`, over rows
    that are plain decimal integers), `for x in [0, 8] { let x = 1;
    assert_eq!(cut(x), 0); }` and `for x in [0, 1] { let p = (x, 9);
    assert_eq!(cut(p.0), 0); }` (a plain name or one tuple field of it,
    spelled once outside its bindings, whose last binding is an immutable
    `let` without attribute or `else` in a block still open at the call,
    holding a plain decimal integer or a single name). The same forms with
    a row that separates the versions (`cut(x % 2 + 6)` pinned to `3`,
    `let x = 6;` pinned to `3`) stay `exposed`, and a step outside these
    forms (an inner loop that binds a name or whose array holds an
    attribute, the column twice, a `let mut`, a second use of the local, a
    later binding of its name, any `use` inside the test function) keeps
    the reading it had.
    An owner that calls itself is run again at each such call, each version
    through its own text (#20229). Given `if n <= 1 { return 1; } n +
    cut(n - 1)` changed from `n * cut(n - 1)`, `assert_eq!(cut(1), 1);`
    and `for n in [0, 1] { assert_eq!(cut(n), 1); }` read
    `weakly_exposed`, and `assert_eq!(cut(4), 24);` stays `exposed`. The
    owner is a free function without generics whose parameters and
    result have one integer type of 8 to 64 bits (not `usize` or
    `isize`), that calls no helper function the fold reads (#18353) and
    of which the diff replaces one line by one line. Its leading
    statements are `if C { return E; }`, and its body holds no
    attribute, no `!` or `-` directly before another, at most 160
    tokens, 8 `if`s and 8 nested brackets. An owner call that needs more
    than 12 nested or 64 calls in all has no value. Any other owner
    keeps the reading it had.

## Test Mapping

- Returned struct or array literals (#20262):
  `crates/ripr/tests/literal_tail_fold.rs`.
- Row arguments one step from the column (#20229):
  `crates/ripr/tests/array_row_argument_step.rs` (the rows that agree, the
  rows that separate the versions, and the steps the reading does not
  follow).
- Literal-row honesty (#19523): `crates/ripr/tests/literal_row_honesty.rs`
  (one refusal case per shape above and the controls that stay `exposed`,
  each checked against a compiled run of the changed and the original owner)
  and the evidence-promotion honesty corpus cases `rust_literal_row_*`. The
  #19606 rows (a string argument that says `as`, and the casts that keep
  their refusal) sit in the same file.

- The old owner of a bare-call pin (#19562):
  `crates/ripr/tests/closed_reader_siblings.rs` (a pin neither real version
  returns, a pin of the old value, an owner the diff does not show whole, the
  single-line control and the guard-return refusal) with the fixture
  `fixtures/owner_pin_guard_and_tail_mixed_pin`.
- Imported name beside a row table (#20274): a constant-row table supplies
  no value of a name that the test reads only under an explicit block `use`
  of it outside the loop body, so
  `{ use k::x; assert_eq!(dbl(x), 12); } for x in [2] {}` is not judged by
  folding `dbl(x)` at the rows. A read inside the loop body, outside the
  importing block, under a glob or `cfg`-gated import, or a non-assert macro
  handed the name keeps the column. The imported value itself is not read.
  Rows in `crates/ripr/tests/literal_row_honesty.rs`; guards in
  `crates/ripr/src/analysis/syntax/owner_pin/skipping_table_tests.rs`.
- Tuple-struct owners and agreeing operands (#12808):
  `crates/ripr/src/analysis/classify/owner_pin/tests/tuple_projection.rs`
  (agreeing operands withheld, distinguishing and unreadable operands kept,
  free-function form, operand order, an equal-on-every-input rewrite, a
  `self_` alias) and the verdict corpus trap case
  `trap-tuple-agreeing-operands`.
- Selected tier literals (#13037): `crates/ripr/tests/tier_value_flow_13037.rs`
  covers direct and added-owner paths, the named guard, input/return-path
  controls, assertion identity and execution order, distinct evidence rows
  and a full row window.
  The seven `tier-flow-13037-*` verdict corpus cases independently retain
  runtime truth for the direct, wrong-input, transformed, masked, discarded,
  opaque-input and unrelated-test shapes.
- Claims payload equality pins (#12304):
  `crates/ripr/tests/wrapped_owner_pins/claims_payload_eq_owner_pin.rs` (the credited twins and
  one negative control per refusal above, the early-`Err` and `None` exit
  directions, the non-`return_value` families, and multi-line invocations: credited
  when the closing line holds only the `;` and a comment, unknown otherwise).
  The inventory rows `claims_assert_ok_eq` / `claims_assert_some_eq` in
  `crates/ripr/tests/rust_assertion_provider_macro_inventory.rs` use a
  `predicate` probe and therefore stay `unknown` on purpose; the
  return-value twins are in the test above.
  (#13558) The same file pins that the claims forms do not credit the
  `field_construction` clone and err-variant gates (`assert_ok_eq!` /
  `assert_some_eq!` over a hand-written `clone` owner and an `Err(..)`
  struct-variant owner stay `unknown`), with the `assert_eq!` twins credited
  on the same subjects.
- Claims payload pins (#9619): `crates/ripr/tests/wrapped_owner_pins/claims_payload_owner_pin.rs`
  (single and grouped import, trailing `assert_err!`, `assert_some!`
  positives; missing, foreign, renamed, locally redefined import, `mut`,
  owner-derived expected value, wrapped operand, method use, converted
  `assert_some!` operand, `path`/`package`/absent dependency and opposite-exit
  binding negatives); verdict-corpus case `lib-claims-assert-ok-unwrap-then-eq`.

- `crates/ripr/tests/result_map_callback.rs`: exact and block-tail forwarding;
  discard/recompute/constant and changed-payload refusals; receiver, binding,
  conditional, chained-adaptor and alias boundaries; per-test Ok/Err, reach-only
  and deferred-observer provenance (#9870). Inactive and receiver-mismatched
  inherent readers must not borrow identity from an async trait reader whose
  Future.map ignores the callback; external globs and shadowed qualified Result
  roots must not establish standard identity. The inherent-entry control pairs an
  Err-only constructed-receiver entry with a direct Ok observer and an ordinary
  non-map method-entry positive. The typed-parameter entry establishes reach but
  is outside the existing helper forwarding/pin shapes; it cannot validate this
  map-only exclusion. Removing the direct-only map guard must reject the
  inherent-entry control without changing helper admission.

- `operand_whitespace.rs`: `established_standard_derives_keep_the_missing_discriminator`
  retains genuine primitive pins beside established standard derives;
  `pricing_corpus_keeps_its_accepted_missing_discriminator` checks the unchanged
  accepted pricing corpus subject and class.
  `derive_and_attribute_expansion_cannot_hide_operator_effects` retains the
  shadowed/custom derive, opaque attribute, item-macro and out-of-line macro
  prelude refusals. Inputs in `tests/fixtures/operand_attributes/` also retain
  the native Add-effect counter controls. The standard-derived primitive input
  is compiled directly by the integration suite; native proc-macro removal
  controls are separate engineering evidence, not claimed by the API assertions.
- Unwrapped `Ok`/`Some` pins (#9619):
  `crates/ripr/tests/wrapped_owner_pins/unwrapped_ok_owner_pin.rs` (direct, reversed, `expect`,
  bound and `Option` positives; `mut`, shadowing, method use, owner-derived
  expected value, `unwrap_or`, `unwrap_err`, `assert_ne!`, other owner,
  discarded unwrap and wrapper- or opposite-exit-binding negatives).
- One-exit owners (#20377): `crates/ripr/tests/single_exit_unwrap_pin.rs`
- A constructor tail below early-return guards (#20528, #22612):
  `crates/ripr/tests/guarded_tail_same_value_pin.rs`
  (`Option`, `Result` and `expect` positives; parity with the wrapped twin for
  an input the change cannot affect, a value neither version returns, a
  computed expectation and `is_some`; a workspace `Result`, a custom `unwrap`
  and an imported `Result` keep the refusal).

- Closure-callback helper facts (#9981): the `closure_callback_*` controls in
  `crates/ripr/src/analysis/facts/test_helpers/tests.rs` (direct, generic
  bound, same-line post-invocation positives; two invoked callbacks, branch,
  loop, early exit, opaque macro, reassignment, async closure, boxed and
  by-reference closures, same-line pre-invocation and repeated spelling,
  cross-module helper negatives) and the unit controls in
  `crates/ripr/src/analysis/syntax/ra/closure_callbacks/tests.rs` (including
  the hidden-macro-exit negatives: a `return` or `?` inside a transparent
  macro's operand of the current call, of a preceding statement or of a tail,
  a return or `?` written in the callback literal, and the benign
  `format!("hi {}", "bob")` operand positive) pin
  observation-fact admission, not a changed-sink or owner-return claim.

- Opaque parameter calls (#9478): the controls in
  `crates/ripr/src/analysis/facts/test_helpers/tests/opaque_parameters.rs`
  (bitflags-shaped positive; call-making closure, assertion on a parameter
  result, parameter-fed self-comparison, mutably borrowed argument, ten
  local-store shapes from review, writes through a `&mut` alias or a struct
  holding one, and called non-parameter binding
  negatives; the parameter-name and lendable-name readers).

- Forwarded closure callbacks (#9981 forwarding residual):
  `plain_helper_forwarding_a_closure_to_a_same_file_invoker_lends_its_later_assertion`
  (the former #9997 pinned negative, now an intended positive),
  `forwarded_closure_is_credited_beside_a_non_closure_parameter_forwarded_bare`,
  `forwarded_closure_credits_the_same_file_invokers_own_observing_assertion`,
  `forwarded_closure_to_an_unresolved_callee_is_a_named_limit_not_credit` and
  `forwarded_closure_shapes_outside_the_grammar_grant_nothing_and_name_nothing`
  in `crates/ripr/src/analysis/facts/test_helpers/tests.rs`;
  `crates/ripr/tests/forwarded_closure_helper.rs` drives the public API: a
  same-file forward reads exactly like the direct-invocation reference, and an
  unresolved forward keeps the never-invoked control's class and strength
  while its row reads `assertion_admission_unproven` with the named evidence
  line (the never-invoked control stays `no_assertion`); two mixed findings
  pin that a genuine `no_assertion` test keeps the finding wording and an
  oracle-bearing test leaves class, oracle and stages unchanged.

- Cloned unused callbacks (#13219):
  `closure_callbacks::tests::cloned_callback_names_keep_the_plain_helper_withhold`
  and `cloned_callback_binding_chains_keep_the_existing_depth_limit` cover the
  syntax boundary, scope/order, alias depth and other-method refusals.
  `facts/test_helpers/tests/cloned_callbacks.rs` exercises the real producer
  and flat/per-file fact agreement, with ordinary-value and call-less positives.
  `crates/ripr/tests/assertion_helper_credit.rs` tests
  `cloned_unused_callbacks_have_no_public_observation_or_oracle` and
  `invoked_literal_and_ordinary_value_clones_keep_public_oracles` require the
  two intended findings and related test before checking observation and oracle
  fields. The false credit is `weakly_exposed` with a strong unrelated oracle;
  checking only that the finding is not `exposed` cannot detect it.
  The regenerable honesty cases `rust_cloned_unused_callback` and
  `rust_bound_cloned_unused_callback` also refuse the repo-wide audit's false
  `strongly_gripped` promotion, pinning both grip and the related test's oracle.
  The literal-unused control and eager-literal/ordinary-value-clone positives
  keep that check sensitive to a blanket refusal. Full, sharded and compact
  classified-seam cache generations invalidate the derived credit; raw file
  facts keep their format and recompute helper credit after loading.

- `crates/ripr/tests/owner_pin_execution/function_pointer.rs`:
  `function_pointer_pins_only_the_observed_owner_value` and
  `function_pointer_runtime_controls_observe_the_same_value` (#9478) compare
  the same admitted and blind/rebound/rival/dead subjects through the public
  API and compiled neutral/wrong-value runs. Every runtime subject must
  compile, enumerate one test and execute it before its outcome is checked.
  The scope-escape, raw-shadow, glob-shadow and cfg-disabled-binding controls
  also live in `fixtures/owner_return_pin_pointer_*` and the evidence-promotion
  honesty corpus, where none may promote the changed return.
  `function_pointer_mask_pins_require_an_individually_discriminating_input`
  and `function_pointer_mask_runtime_controls_match_the_selected_input`
  keep partial-bit inputs uncredited while an all-bit input catches a narrower
  mask, including qualified/reversed calls and additional unread aliases.
  `function_pointer_rebound_mask_inputs_do_not_pin_the_changed_mask` and
  `function_pointer_rebound_mask_runtime_controls_miss_the_narrower_mask`
  retain owner-side constant and partial-bit shadows: an all-bit argument
  cannot pin the mask when both neutral and narrower masks pass the same
  one-test native assertion. The constant-shadow case is also retained in
  `fixtures/owner_return_pin_pointer_mask_rebound` and the honesty corpus.

  `function_pointer_invisible_inputs_withhold_exposure` and
  `function_pointer_invisible_runtime_controls_match_the_input` retain bare,
  qualified and reversed pointer calls, plus direct-call twins. Both versions
  pass at a neutral input; a separating input fails the baseline. The neutral
  pointer case is retained in `fixtures/owner_return_pin_pointer_invisible_input`.

- Unit (`crates/ripr/src/analysis/classify/owner_pin/tests.rs`): the bytes
  shape; trait scope; competing definitions (override, inherent twin,
  `macro_rules!` body, forward, free twin); receiver typing; slice-method
  names; inherent receivers; bare calls (associated twin, free twin, local
  binding, `for`/closure/parameter/macro bindings, `use .. as` renames);
  the return-path gate, including conditionally evaluated tails, spaced
  macros and the sole early `return None;`/`Err` source
  (`an_early_return_is_pinned_when_it_is_the_only_source_of_its_value`,
  `an_early_err_return_needs_to_be_the_only_err_source`,
  `an_early_return_pin_admits_only_the_value_that_return_produces`,
  `an_early_some_or_ok_return_is_pinned_beside_opposite_exits`,
  `an_error_path_probe_is_pinned_like_a_changed_err_return`); early
  error-variant pins (#7063:
  `an_early_err_variant_return_is_pinned_when_no_other_exit_builds_it`,
  `an_early_err_variant_pin_admits_only_its_variant_through_derived_equality`,
  `an_early_err_variant_pin_refuses_what_can_build_its_variant_unseen`,
  `an_early_err_variant_pin_reads_only_the_owner_result`,
  `an_early_err_variant_pin_refuses_a_test_file_that_rebinds_the_enum`,
  `only_a_declared_enum_variant_completes_the_error_witness`; in
  `crates/ripr/src/analysis/classify/propagation_witness/tests.rs`,
  `a_payload_carrying_err_on_its_own_line_completes_the_error_witness`; in
  `crates/ripr/src/analysis/classify/reveal/tests.rs`, `a_payload_change_needs_the_whole_value_owner_pin`,
  `a_sibling_exclusion_does_not_confirm_a_payload_only_change`);
  literal `matches!` pins
  (`a_literal_matches_pattern_pins_the_owner_value`); rendered scalar pins
  (`a_scalar_rendering_compared_with_exact_text_pins`,
  `each_refusal_names_the_gate_that_failed`); exact projections
  (`an_integer_projection_that_keeps_the_value_pins`,
  `a_one_element_vec_indexed_at_zero_pins_the_owner`);
  inline constructor receivers
  (`an_inline_constructor_types_the_receiver_like_a_binding`); associated
  `T::name(..)` calls (#6617:
  `associated_function_pins_through_a_directly_imported_owner_type`,
  `associated_function_pin_refuses_other_names_for_the_type`,
  `associated_function_pin_is_not_established_beside_a_competitor`,
  `associated_function_pin_resolves_the_importing_crate_through_manifests`,
  `bare_call_names_only_a_module_level_function`); module-path
  calls and let-bound results (#6974:
  `a_path_through_the_owners_own_crate_pins_the_owner`,
  `a_path_that_may_leave_the_owners_crate_is_not_a_pin`,
  `a_crate_relative_path_in_another_target_is_not_the_owners_crate`,
  `the_owners_library_name_roots_a_path_from_another_crate`,
  `a_result_bound_once_and_only_asserted_pins_like_the_call`,
  `a_scalar_result_read_by_other_assertions_still_pins` and
  `a_shadowed_primitive_return_is_not_a_scalar` (cell-0094),
  `review_holes_in_path_and_let_bound_pins_stay_closed`,
  `a_test_crate_binding_of_the_library_name_shadows_the_dependency`,
  `a_rename_to_the_owners_name_or_a_type_of_it_defeats_every_path`,
  `test_crate_bindings_of_the_root_are_read_from_that_crate_only`,
  `a_path_must_resolve_to_the_owners_own_module`,
  `rev3_review_false_pins_stay_closed`,
  `an_integration_path_is_closed_to_raw_and_macro_shadows`,
  `a_macro_that_may_emit_the_owners_name_defeats_every_path`,
  `an_expected_binding_ripr_cannot_read_is_not_a_distinct_value`,
  `a_bound_method_result_pins_like_the_method_call`,
  `an_unreadable_expected_binding_is_scanned_only_beside_another_owner_call`,
  `a_cfg_gated_owner_is_not_reached_by_a_path`); crate-local
  bindings in another target
  (`a_crate_local_binding_in_another_target_does_not_reach_the_test`,
  `a_crate_local_site_another_crate_can_compile_stays_workspace_wide`,
  `a_module_child_of_an_ambiguous_include_fragment_stays_workspace_wide`,
  `a_withheld_crate_roots_private_glob_is_routed_by_root`); plain `assert_eq!` against an owner-free value, `#[should_panic]`
  and assertions outside the test body; by-value prelude method names;
  constructor signatures; unit-struct receivers
  (`unit_struct_receiver_is_typed_by_its_own_name`,
  `unit_struct_value_admits_only_spellings_nothing_else_can_bind`,
  `edition_2024_into_future_is_a_by_value_prelude_method`,
  `iterator_by_value_comparisons_are_prelude_methods`,
  `unstable_is_partitioned_custom_default_is_admitted`);
  macro-bound, aliased and parameter receivers;
  lexical fallback; the item-container fact.
- Unit borrowed check-helper controls
  (`crates/ripr/src/analysis/classify/owner_pin/tests/helper_pins.rs`, #6482):
  `an_eagerly_called_local_check_helper_lends_its_assertion` (plain,
  `#[track_caller]`, one eager plus one deferred call, a `for` loop over a
  non-empty array); `a_helper_call_off_the_eager_path_lends_nothing`
  (a loop over a non-constant iterator, branch,
  uninvoked closure, argument, after `return`, cfg-attributed, `async`
  block, qualified path, macro operand, untrusted macro);
  `a_call_that_may_not_name_the_helper_lends_nothing` (closure and nested-fn
  shadows, `use` in the test, duplicate definition in another module, helper
  outside the test's module);
  `only_a_plain_helper_that_runs_to_its_end_lends_its_assertion` (generic,
  early `return`, a `return` on one match arm, return type, assertion in a
  loop, a match arm or an `if let` branch, untrusted macro, cfg attribute,
  `async fn`); `a_helper_that_rebinds_or_feeds_back_the_owner_is_not_a_pin`
  (owner name as a helper parameter, owner called in a call-site argument);
  `the_indexed_helper_assertion_is_the_admitted_one` (the index's own
  helper crediting yields the coordinate the admission accepts);
  `only_producer_credited_helper_calls_lend_an_assertion` (through
  `build_index`, the table loop reaches `test.assertions` and a directly
  invoked closure does not);
  `a_borrowed_assertion_takes_neither_the_path_nor_the_let_bound_pin`;
  `a_helper_that_names_the_owner_twice_lends_nothing`; and
  `a_helper_scoped_assert_eq_binding_refuses_the_loan` (an empty or
  forwarding `macro_rules! assert_eq` inside the helper's body). Each
  negative test carries the positive control, so the six admission tests
  fail with the admission removed, and removing any one gate fails exactly
  its own test. `the_loan_maps_only_plain_parameters_and_lone_eager_calls`
  pins the loan facts RIPR-SPEC-0186 pairing reads.
- Unit execution and macro context controls: `owner_pin_requires_an_executed_assertion_context`,
  `owner_pin_requires_unambiguous_standard_assert_eq`, `owner_pin_refuses_ambiguous_oracle_coordinates`,
  `owner_pin_macro_ambiguity_in_other_files_and_run_memo`,
  `owner_pin_closure_call_must_share_the_bindings_live_scope`, and
  `shared_return_admission_uses_the_outer_invocation_identity`,
  `serial_test_locks_keep_the_pin_and_other_attributes_refuse_it`,
  `a_rebound_test_attribute_refuses_the_pin_and_the_builtin_keeps_it` (with the
  honesty-corpus control `rust_owner_pin_rebound_test_attribute`, fixture
  `owner_return_pin_rebound_test_attribute`), and
  `owner_pin_requires_test_item_ancestry_and_enabled_cfg` in the same test module.
- Bitwise tails (#6675): `a_bitwise_or_tail_is_unconditional_but_closures_and_lazy_or_are_not`
  and `bitwise_pipe_reading_distinguishes_operand_position`; the public-API
  controls in `crates/ripr/tests/bitwise_or_return_pin.rs`.
- Clone field pins (#6692): `a_clone_compared_with_its_own_receiver_pins_its_fields`,
  `a_clone_field_pin_needs_derived_equality_and_the_returned_literal` and
  `a_clone_field_pin_needs_a_field_type_that_compares_by_value` and
  `a_clone_field_pin_needs_a_receiver_built_without_the_clone` and
  `a_clone_field_pin_refuses_generic_types_and_instantiated_impls` in the same
  test module; `a_clone_field_owner_pin_is_credited_only_through_reveals_gates`
  in `crates/ripr/src/analysis/classify/reveal/tests.rs`; the public-API controls in
  `crates/ripr/tests/clone_field_whole_equality.rs`.
- CFG authority (`analysis/facts/cfg_predicates/tests.rs`):
  `test_build_availability_preserves_unknown_and_boolean_identity` and
  `test_build_availability_refuses_raw_attribute_heads` distinguish
  enabled, disabled, unknown and malformed inputs without changing role classification.
- Integration (`crates/ripr/tests/owner_pin_execution.rs`):
  `owner_pin_matched_static_and_runtime_controls` (twenty fixtures, two library variants),
  `owner_pin_token_overlap_cannot_bypass_oracle_admission`,
  `owner_pin_shared_admission_keeps_credit_on_one_admitted_oracle` (six mixed cases), and
  `owner_pin_refused_rows_do_not_crowd_out_admitted_oracles` (eight related tests),
  and `owner_pin_review_admission_controls` (six public-API review regressions).
  `local_empty_macro_preserves_independent_equality_execution` compares static
  admission with compiled correct/wrong subjects for local empty, returning,
  imported, ambiguous, shadowed and disabled declarations. The property
  quarantine integration retains its named/direct/helper mixed positives.
  The execution fixtures and their JSON/human outputs are mapped in `.ripr/traceability.toml`.
  `bool_owner_assert_pin_matched_static_and_runtime_controls` runs seventeen
  bool-owner layouts (both boundary sides, let-bound inputs and let-bound
  results, a crate-qualified call, far inputs only, one side only, a
  let-bound disjunction, a reassigned mutable binding, a shadowing closure, an
  uncalled closure, a boundary call or binding only in a message argument or
  an operand comment, and a boundary call left unasserted on the assertion's
  line) against the rewrite and a `<` mutant; only the four `exposed` layouts
  fail on the mutant.
  `unit_struct_receiver_matched_static_and_runtime_controls` (#7083) pins a
  kept trait default through `Unit.advance()` and through `let unit = Unit;`,
  and refuses an impl that overrides the default; only the two `exposed`
  layouts fail on a `4 + self.step()` mutant.
  `reexported_value_under_a_unit_struct_name_is_not_credited` imports a
  `pub use std::u32::MAX;` re-export over a unit struct `MAX`, and
  `out_of_workspace_item_macro_emits_unread_unit_binding` (#7160) invokes a
  dependency `macro_rules!` at item position that re-exports `MAX` without
  naming it in the arguments; both keep the mutant green at `weakly_exposed`.
  `aliased_outside_module_beside_a_same_named_module_is_not_credited` globs
  `use std::u32 as nums;` beside an unrelated `mod nums`; in both the mutant
  passes and the finding reads `weakly_exposed`.
  `unstable_is_partitioned_custom_default_matched_controls` (#7098 review)
  credits a custom `is_partitioned` default through a receiver that also
  implements `Iterator` — the std method is still unstable on 1.95, so the
  mutant fails; `raw_path_shadow_module_keeps_the_mutant_green` (#7098
  review) loads a rival `Unit` from a `#[r#path]`-named non-`.rs` module,
  and the mutant passes while the finding refuses.
- Binding-free local wrappers (#6648): `owner_pin/tests.rs`
  `a_local_wrapper_that_cannot_bind_a_name_keeps_assert_eq_trusted`.
- Macro-body bindings (#5991): `owner_pin/tests.rs`
  `a_macro_body_that_binds_a_trusted_name_makes_it_ambiguous`,
  `a_macro_body_site_names_the_macro_and_its_reach`, and the body rows of
  `stored_macro_candidates_record_each_binding_construct`.
- Short-circuit tail propagation (#8037): `crates/ripr/src/analysis/classify/propagation_witness/tests.rs`
  `short_circuit_owner_tail_completes_only_an_admitted_chain`;
  `crates/ripr/tests/short_circuit_or_tail.rs`
  `an_or_tail_run_to_its_end_by_a_table_is_exposed` and
  `an_or_tail_whose_changed_operand_never_runs_stays_below_exposed`.
- Dropped or added guard operands (#8361): `crates/ripr/src/analysis/classify/owner_pin/short_circuit/tests.rs`
  unit tests `a_guard_operand_change_is_whole_top_level_operands_only`,
  `guard_operand_runs_agree_only_when_every_run_reads_the_identity_value`,
  `layout_whitespace_cannot_invert_the_chain_direction`,
  `layout_whitespace_does_not_hide_a_retained_operand`,
  `a_char_literal_operator_is_not_an_arithmetic_split`,
  `a_quote_char_literal_does_not_flip_the_literal_scan`,
  `whitespace_inside_a_raw_string_with_an_inner_quote_is_content` (#15021),
  `a_space_that_separates_words_is_part_of_the_retained_operand`,
  `a_layout_only_generic_close_keeps_the_dropped_guard_read`,
  `a_tuple_field_spacing_edit_keeps_the_dropped_guard_read` and
  `operand_tokens_split_words_and_merge_punctuation_runs`;
  `crates/ripr/tests/short_circuit_or_tail.rs`
  `a_dropped_guard_no_pinned_call_makes_decide_stays_below_exposed`,
  `a_dropped_guard_a_pinned_call_makes_decide_keeps_its_exposure`,
  `an_added_guard_follows_the_same_agreement_rule`,
  `the_substituted_rendered_call_withholds_exactly_like_the_direct_pin`,
  `a_substituted_call_reads_the_tests_scope_not_a_same_named_helper_parameter` and
  `a_word_merged_across_a_space_is_a_rewritten_operand_not_a_dropped_guard`.
  The corpus case is
  `benchmarks/stub_quality/cases/D_unsafe_const`. In the evidence-promotion
  honesty corpus (RIPR-SPEC-0108), `rust_guard_operand_dropped_agreement`
  (`fixtures/guard_operand_dropped_agreement`) stays `weakly_exposed` and
  its positive control `rust_guard_operand_added_deciding_row`
  (`fixtures/guard_operand_added_deciding_row`) stays `exposed`.
- Short-circuit tails (#7969): `crates/ripr/src/analysis/classify/owner_pin/short_circuit/tests.rs` unit tests
  `reads_homogeneous_comparison_chains_over_parameters`,
  `refuses_anything_that_can_call_panic_or_mix_operators`,
  `evaluates_operands_on_literal_values`,
  `reads_plain_string_equality_chains_and_refuses_the_rest` (#15030);
  fixtures `rust_predicate_appended_str_arm_truth_assert` and
  `rust_predicate_appended_str_arm_false_side_only`; `owner_pin/tests.rs`
  `a_short_circuit_tail_pins_only_on_a_call_that_runs_every_operand`,
  `a_short_circuit_tail_refuses_impure_or_mixed_chains`,
  `a_short_circuit_tail_refuses_a_body_with_earlier_statements`,
  `a_short_circuit_table_column_counts_only_inside_its_loop`;
  `owner_pin/tests/helper_pins.rs`
  `a_short_circuit_tail_reads_helper_calls_by_parameter`.
- Bool-owner unit tests: `a_bare_assert_pins_a_bool_owner_to_true_or_false`,
  `a_bare_assert_pins_nothing_on_a_non_bool_owner`,
  `a_bare_assert_keeps_the_owner_binding_defeats`; pairing unit test
  `line_activation_does_not_pair_through_another_owner_call_on_the_line`,
  `comments_and_strings_in_operands_do_not_pair`,
  `quoted_owner_text_on_the_line_keeps_the_activation_fallback`.
- Fixtures: `fixtures/owner_return_pin_trait_method`,
  `fixtures/owner_return_pin_identity_traps`; re-blessed
  `fixtures/infect_value_returned`, `fixtures/infect_wildcard_discard`,
  `fixtures/tail_comparison_boundary`, whose tests pin a free owner's
  unconditional tail.

- Owners that call themselves (#20229):
  `crates/ripr/tests/recursive_owner_same_value.rs` (inputs that agree,
  inputs that separate the versions, and owners the fold does not run).
- Let-bound lone-equality pins (#14085):
  `crates/ripr/tests/let_bound_lone_equality_pin.rs`
  (`a_let_bound_result_compared_by_a_lone_equality_pins_the_owner`,
  `refused_bindings_and_conditions_lend_no_lone_equality_pin`,
  `an_equality_the_test_never_runs_stays_unrevealed`); message-argument
  mentions (#14158): `a_binding_named_again_in_the_message_arguments_still_pins`,
  `a_message_mention_lends_nothing_the_compared_operands_do_not`.
- Check-helper argument pins: `crates/ripr/tests/check_helper_argument_pins.rs`
  (`a_helper_comparing_its_parameters_pins_the_arguments_the_test_passes`,
  `a_direct_template_rendering_pins_a_scalar_owner`,
  `decoy_helper_arguments_lend_no_pin`); unit
  `crates/ripr/src/analysis/classify/owner_pin/helper_arguments/tests.rs`
  (`reads_only_an_exact_bare_or_propagated_call_statement`,
  `reads_a_template_around_one_placeholder`,
  `reads_parameter_types_without_spacing`,
  `reads_only_literal_expected_values`, `compares_only_one_by_value_type`);
  verdict-corpus case
  `spec0231-oracle-helper-assert-json-eq`.

### Generated owners (#9478)

- `crates/ripr/tests/indirect_owner_limit.rs`:
  `an_expandable_owner_macro_edit_pinned_exactly_is_credited`,
  `generated_owner_edits_without_a_discriminating_pin_are_not_credited`,
  `an_expandable_item_macro_owner_stays_withheld_and_says_it_was_read`,
  `an_item_macro_outside_the_bounded_expansion_keeps_the_unexpanded_advice`;
  #19550: `a_generated_owner_called_through_super_is_credited`,
  `a_generated_owner_whose_template_spells_the_name_is_credited`,
  `a_generated_owner_inside_an_r_module_is_credited`,
  `a_generated_owner_beside_a_rival_macro_stays_withheld`,
  `an_assertion_on_another_function_of_the_generated_name_stays_withheld`;
  verdict-corpus case `shape-hostile-macro-defined-owner`.
- Unit: `syntax::generated_owner_macros::tests`
  (`the_changed_tail_is_the_one_difference_between_two_expansions`,
  `a_change_outside_the_tail_or_no_change_has_no_changed_tail`,
  `the_invocation_start_names_only_the_generating_invocation`),
  `facts::macro_generated_owners::tests`
  (`a_one_line_invocation_edit_changes_the_generated_tail`,
  `an_edit_that_renames_the_owner_or_changes_nothing_has_no_change`),
  `classify::macro_item_names::tests::may_define_beside_skips_only_the_named_invocation`.

### Bounded `.map(owner)` iterator chains (#9478 slice A)

An `assert_eq!` whose one operand is a bounded iterator chain and whose other
operand is a literal `Vec` is admitted as a call of the owner on the first
literal input at which the changed behavior is visible when all of these hold: the chain's input is a literal integer
sequence read through `.into_iter()`, `.iter()` or `.iter_mut()`; its adapter is
one `.map(owner)` with a simple owner path, followed by `.collect::<Vec<_>>()`;
the path resolves to the owner by the same owner-identity gates as a direct
call (a qualified path must resolve through the shared call identity); the
owner body folds each input to exactly the expected literal elements; and the
changed behavior is visible at some input: the first input where it is visible
is the representative call, and a change invisible at every input is refused
(#12841). Unresolved, shadowed, foreign same-name, non-literal, closure, generic-adapter and
non-matching chains are refused. The owner pin credits before the function-value
limit (RIPR-SPEC-0240) is consulted, so the limit needs no bounded-chain
exception. A refused chain that still names the owner as a value keeps that
limit and reads `static_unknown`; a chain that does not name the owner as a
value (a shadowing local binding, a foreign same-name function) is decided by the
ordinary classification rules.
Implementation: `substitute_owner_call`.

### Plain block operands (#20287)

An `assert_eq!` whose one operand is a plain block ending in a call of the
owner, and whose other operand is a literal, is read as that call:
`assert_eq!({ let y = 6; cut(y) }, 3);` is `assert_eq!(cut(6), 3);`. The
block may be parenthesized. It carries no label, modifier (`unsafe`, `async`,
`const`, `try`) or attribute. Each statement is `let <name> = <literal>;`
with an immutable plain name, no type annotation, no `else`, no attribute and
an integer, `bool` or `char` literal, and no two statements bind one name.
The tail is one path-spelled call with no macro call, closure, nested block
or item; its arguments name nothing but the block's own bindings, each as a
whole one-segment path expression. The reading writes each literal in place
of its name. It applies to a sync free function returning a primitive scalar,
under the same mask and same-value gates as the function-pointer reading
(#9478), and every owner-identity and execution gate then judges the call.
Refused, keeping the earlier reading: a block that reads a name bound
outside it, a `use`, item, `mut` binding or expression statement in the
block, and a tail that is more than the one call. Not read yet: a block bound
by `let` before the assertion, and a call inside a closure.
Implementation: `classify/owner_pin/block_tail.rs` (`block_tail_reading`).
Tests: `crates/ripr/tests/block_tail_owner_call.rs`,
`classify::owner_pin::block_tail::tests`.

## Implementation Mapping

- `crates/ripr/src/analysis/classifier.rs`: `generated_owner_probe` reads an
  ownerless one-line invocation edit as the generated function's tail edit
  (`facts::generated_owner_change`, `syntax::changed_owner_tail`) (#9478);
  `syntax/source_snapshot.rs` reads the generated owner's item nesting from
  its invocation; `classify/owner_pin.rs` (`scope_has_owner_twin`) and
  `classify/context.rs` (`generated_owner_invocation`, with
  `MacroSites::may_define_beside`) skip only the owner's own invocation.

- `crates/ripr/src/analysis/facts/test_helpers.rs` and
  `crates/ripr/src/analysis/syntax/ra/closure_callbacks.rs`: same-file
  closure-callback observation facts (`closure_argument_positions`,
  `invoked_callback_params`, source-position ordering in `starts_after`).

- `crates/ripr/src/analysis/extract/calls/function_alias.rs`: shared bounded
  alias reader and `local_fn_pointer_call`; `extract/calls/path_value_map.rs`
  adds synthetic owner calls for bounded `.map(owner)` chains; `extract/calls.rs`
  retains the call-fact producer and its per-line budget. The scalar free-function pin
  resolves the returned path through its existing identity gates (#9478).

- `crates/ripr/tests/owner_pin_execution/path_value.rs`:
  `path_value_pins_only_the_observed_owner` (#9478 slice A) compares bare,
  qualified, unresolved, shadowed, foreign same-name and blind `.map(owner)`
  subjects through the public API.

- `crates/ripr/src/analysis/syntax/ra.rs`: `function_item_fact` fills
  `FunctionFact.item`.
- `crates/ripr/src/analysis/facts/model.rs`: `FunctionContainer`,
  `FunctionItemFact`.
- `crates/ripr/src/analysis/classify/owner_pin.rs`: `OwnerReturnPin`
  (`establish` for the owner-side gates, `admits` for the test-side gates;
  `OwnerPinSyntax::admits_equality_assertion` applies shared context independently
  of whether an owner-return pin can be established).
- `crates/ripr/src/analysis/classify/reveal.rs`: the pin joins the
  confirmation signals behind the family, oracle-kind and owner-binding
  defeats. `analyze_related_assertions` applies shared context before matching
  or credit and preserves refused assertions only as zero-oracle relations; `file_imports_own_item`; `::`-rooted `use` paths.
- `crates/ripr/src/analysis/classify/owner_pin/short_circuit.rs`:
  `ShortCircuitTail` (#7969), the `ReturnPathGate::ShortCircuit` owner
  side and its per-run test-side check.
- `crates/ripr/src/analysis/classify/owner_pin/helper_arguments.rs`:
  check-helper argument substitution, literal expected values and rendered
  template reading; `OwnerReturnPin::substituted_helper_operands` and
  `substituted_pin` apply them before the operand readings, and the
  seam-cache generations move to classified full `1.84`, sharded and
  compact `0.90`.
- `crates/ripr/src/analysis/classify/operand_pin.rs`: rule 7's
  operand-only pin, applied in `classifier/evidence.rs`.
- `crates/ripr/src/analysis/classifier/evidence.rs`: establishes the pin
  once per probe and supplies the shared context-admission callback.
- `crates/ripr/src/analysis/classifier/finding.rs` and `classify/decision.rs`:
  project the existing stage verdict into execution/binding guidance and
  missing evidence, without changing classification or confidence arithmetic.
- `crates/ripr/src/analysis/syntax/owner_pin.rs`: private bounded assertion
  execution-context query. `local_helper_assertions` and `plain_check_helper`
  own rule 7's context and identity gates; `OwnerPinAssertions::helper_loan`
  reports whether an admitted assertion was borrowed, from which helper, and
  through which eager calls. `OwnerPinSyntax` in the classifier memoizes the
  workspace macro scan and per-file context across probes in one immutable
  index; no output or serialized `OracleFact` field changes.
- `crates/ripr/src/analysis/facts/cfg_predicates.rs`: bounded test-build
  availability reuses the canonical lexer; the existing test-only role query
  retains its separate contract. Out-of-line resolution remains owned by
  existing `FileFacts::role_provenance`, not by the admission consumer.
- `crates/ripr/src/analysis/workspace/cargo_targets.rs`: `ManifestInventory`
  carries cargo metadata's per-target `test` flag (#7265) and compares
  `required-features` against the package's default-enabled features from
  the same metadata document (#7266). A `[[test]] test = false` target,
  or one whose required features are unmet under cargo defaults,
  including `path = "tests/../tests/gate.rs"`, is not `HarnessEnabled`;
  `cargo_test_collection_skipped` is the producer skip query. Unavailable
  metadata is not a skip. ripr does not thread `--features` /
  `--all-features` into the metadata probe. Since #15079 the analyzed set
  also holds the features other workspace members' path dependencies
  request, as a workspace-wide `cargo test` unifies them (RIPR-SPEC-0356
  owns that rule).
- `crates/ripr/src/analysis/facts/test_helpers.rs`: same-file helper
  crediting. Rule 7 (#7125) also credits a unique top-level `Production`
  helper in a crate-root integration-test target (`tests/<name>.rs` or
  `tests/<name>/main.rs` relative to the nearest owning manifest,
  including a package nested under `tests/`) without changing its item
  role, and only when that helper's parser-backed oracles include
  `assert_eq!`. `assert!` and harness `.contains()` helpers stay
  uncredited so RIPR-SPEC-0114's last-established edge and
  RIPR-SPEC-0155's harness oracles stay intact. Nested `tests/support/`
  (including `tests/support/tests/`), `benches/`, `examples/` (including
  `examples/tests/`), `src/tests/`, and other production-file helpers stay
  out. Undeclared `tests/*.rs` files left unbuilt by `autotests = false`
  are dropped before this producer (#6965). Nested-package credit
  additionally requires Cargo metadata membership so `[workspace] exclude`
  cannot become test evidence; an established `harness = false` or
  `test = false` or unmet-`required-features` target is not credited.
  Root-package autotest roots
  otherwise stay path-shape.
- `crates/ripr/src/analysis/seam_cache.rs`: classified `1.25`, sharded `0.31`,
  compact `0.31` invalidate stale false credit. File-fact `1.15` from #4748 is preserved;
  the query reads existing indexed source, so no file-fact migration is needed.
  The new classified generation also rejects favorable results from published
  candidate 740098f5, whose post-reveal pairing could re-use refused assertions.
  The statement-prefix refinement changes no serialized fact shape.
  Rule 7 (#6482) moves classified full `1.54`, sharded and compact `0.60`, so
  a warm hit cannot keep a check helper's assertion uncredited; file facts
  are unchanged. Integration-target helpers (#7125) move classified full
  `1.61`, sharded and compact `0.67` so a warm `1.60` hit cannot keep a
  `tests/*.rs` `assert!` / `.contains()` helper over-credited.

## Metrics

- `owner_return_pin_false_exposed` — zero: no fixture or replay finding
  gains `exposed` through the pin unless its confirming assertion is a
  complete call that names the owner on the changed return path.

### Shared boolean check-helper collection (#7788)

The shared parser-backed helper execution admission collects bare `assert!`
alongside `assert_eq!` under the same eager-call, no-return, unique helper and
macro-binding gates. This preserves legitimate boolean assertions borrowed by
MatchArm tests when RIPR-SPEC-0229 gates their execution. It does not admit
fallible helper results, `ensure!`, qualified macros or arbitrary helper calls.
The existing bool owner-return matcher may consume these admitted facts only
under its separate whole-result operand and owner-call identity rules.

The separate rule-7 source-role eligibility for top-level `Production` helpers
in integration targets continues to require `assert_eq!`; this change does not
expand integration-helper discovery or harness ownership.

## Literal JSON construction admission (#7776)

A bare `json!` with a visible unchanged canonical `use serde_json::json`
(or grouped import) may construct data before an equality or inside its operands.
This supplies execution context only; owner, path activation, propagation and
value discrimination still require their existing witnesses.

The initial closed grammar accepts Rust-valid JSON string/boolean/null literals, unsuffixed i32 integers,
finite float literals, arrays and string-keyed objects. It refuses interpolated expressions,
calls, nested macros, raw/byte/suffixed literals, split numeric tokens, trailing
commas and unsupported syntax. A constructor name never supplies an oracle.

Registry authority is limited to serde_json 1.0.151, crates.io checksum
`c841b55ecdae098c80dcae9cf767f6f8a0c2cdb3416bbef72181df4d0fe73f14`,
1.0.154, checksum
`e7e9cc8b1b85264074fbcc02a88680c4096b1e47df8f739dceb03bf482f04bd6`,
and 1.0.157, checksum
`debc07d7854b58dfc9e9b75c1ed833dbc8fa7e5a1458fc0c7e33d217567eb9cc`,
whose macro expansion has no enclosing-function exit for this literal grammar.
Each version is accepted only with its own checksum. The 1.0.154 audit (#14116)
found `src/macros.rs` byte-identical to 1.0.151; its other source changes
(`-0` text parsing, `as_f32` finiteness, the `preserve_order` hasher and
raw-value error positions) are outside the `json!` literal expansion. The
1.0.157 audit found `src/macros.rs` byte-identical to 1.0.154; its other
source changes (the RUSTSEC-2026-0649, -0650 and -0659 fixes in `de.rs`,
`raw.rs`, `read.rs` and `error.rs`, buffered `Display` for `Value`, and a
build-script `private` module) are outside the `json!` literal expansion. A new
release is added by re-reading `src/macros.rs` at that version and extending
`AUDITED_JSON_RELEASES`; persisted classifications key on the analyzer build
identity, so no cache generation bump is needed.
The analysis root must declare this dependency directly or in its workspace
dependency table, or (#14116) name a workspace member that declares it in its
own normal or dev dependency table. Member entries are read as written: a
relative path of plain `/`-separated components, optionally ending in one `*`
component (`crates/*`); any other glob, a `.`, `..` or empty component, or an
absolute path is not read, and more than 256 distinct member directories
leaves the root ineligible. `workspace.exclude` is not applied here. This check only decides whether
the metadata process runs. Offline locked Cargo metadata must resolve one canonical package
and the importing package's unique package edge with matching normal/dev contexts. Optional, renamed,
conditional, path/git/alternate-registry and ambiguous edges refuse.

Offline Cargo refuses that resolved graph whenever any locked package was never
downloaded: in a fresh clone, in a CI job that only runs ripr, and after a build,
which skips packages for other platforms. When it exits with a code, the edge is
established from `cargo metadata --no-deps` (the same offline, locked and bounded
process) and the workspace lockfile instead, and only for `serde_json`. The
lockfile must hold exactly one `serde_json`, at an audited version, source and
checksum. Every workspace member must have exactly one sourceless lock entry
with its name and version, that entry must name each dependency the member
declares, and each crates.io requirement must admit a locked version; otherwise
Cargo would have to change the lock, and the receipt is refused. The importing
package's declaration keeps every refusal above. This uses
rule 7a's existing bounded metadata process and strict configuration snapshot;
ambient registry and ancestor/nested source replacements refuse. Windows environment names are canonicalized before registry/home checks. Manifest/config/
lock identity is checked once per importing file per analysis and rechecked by
the next analysis (#16038); it affects classified-cache reuse.

Visible local, imported, cross-file namespace and workspace macro bindings
remain subject to the shared fail-closed admission checks. An unavailable or
unsupported receipt retains the execution/binding refusal; uncalled closures,
shadowed assertions/owners and alternate return paths retain their existing stops.
Ordinary Cargo executable/registry-cache integrity remains an instrument
assumption, as in rule 7a; this does not authenticate a hostile compiler or SDK.

Matched fixtures preserve the didSave #17745 literal constructor test body and
root/nested controls. Correct and deliberately wrong callback libraries execute
one unignored test each. The fake constructor emits `return` and lets the wrong
callback pass; the eight ineffective fixture controls have independent honesty
corpus entries. The documentHighlight `range()` interpolation remains unsupported.
A nested literal is admitted for observation but remains weakly exposed when the
existing owner-call argument pin is unavailable; this leaf does not relax that
authority. Withheld diff-index source bindings receive the same constructor scan.
Full frozen consumer replay is separate from fixture admission and never clears
consumer gates, missing IDs or unrelated propagation residuals by absence.

### Changes the asserted inputs cannot tell apart (#8659)

An exact pin shows the test checks the owner's value, not that the checked
input reaches the change. `base * 2u64.pow(attempt)` changed to
`3u64.pow(attempt)` with `assert_eq!(backoff_ms(0, 100), 100)` passes on both
versions (`3^0 == 2^0`), as does `attempt.min(5)` raised to `min(6)` with
`assert_eq!(capped(3), 3)`. A `return_value` probe's infection stage therefore
reads `weak` instead of `yes` when all of the following hold, and every
unmet condition keeps today's reading:

1. The owner is a free function the integer constant fold can evaluate (the
   #6026 fold, which also evaluates `.pow(n)`, `.min(n)` and `.max(n)` on
   integer values, and, since #10737, the bitwise operators `& | ^`, the
   shifts `<< >>`, `.clamp(lo, hi)` and `.saturating_add`/`.saturating_sub`
   through the declared return width), the probe carries its `before` text,
   and that text replaces the current text exactly once in the owner's body.
2. No other function calls the owner by name (the same guard the `&&`/`||`
   skipped-operand reading uses).
3. At least one related test names the owner, and every such test is a plain
   test (no case table, no local shadow of the owner's name) whose
   assertions are all equality assertions whose first operand is one bare
   owner call with literal arguments that fold, or relational assertions
   (`assert!(left > right)` with `<`, `<=`, `>`, `>=` or `!=`, no `&&`/`||`)
   whose sides are each a literal expression or one bare owner call with
   literal arguments that fold, and whose comparison has the same truth value
   under the current and the baseline body (`backoff_ms(3, 100) >
   backoff_ms(1, 100)` is true for `2^n` and `3^n`; `backoff_ms(3, 100) >
   1000` is not, so that test keeps the credit).
   The owner's name inside a comment or a string of the test (an assertion
   message, a `println!` format string) is prose, not a call: mentions are
   counted with comment and string contents erased, so prose neither makes a
   test name the owner nor counts as a call the fold did not see (#17956). An
   argument that is a plain name resolves to an integer literal only when the
   code of the test spells that name first as the binder of one immutable
   `let name = <integer literal>;` whose block is still open at every later
   spelling, and after that only as a whole argument of the one call
   (`price(a, a)`: as many times as the call's arguments hold the name, in
   one flat argument list) or as the whole initializer of another plain `let`
   (`let b = a;`), which is read through to the literal for up to four
   copies. Any other spelling leaves the fold unread (#17956, #20188), and so
   does a `let` under a `cfg` attribute, which may be compiled out. An argument
   that is a const-style name (`price(A, A)`) resolves to the literal of the
   test file's `const` only when the file's text settles what the name is: the
   file declares the name exactly once in any role, as an unattributed `const
   A: <integer type> = <decimal literal>;` that fits its type (16 bits for
   `usize` and `isize`) and is a direct item of the scope holding the test
   `fn`, or of the file when that scope is a direct `mod` of the file whose own
   items include `use super::*;`; no `use` in the file spells the name; the
   test `fn` holds no item of its own and invokes only standard assertion and
   formatting macros, with no `const`, `static` or `use` token in its text; for
   a const of the file read from that `mod`, no macro call sits outside a `fn`
   body in the `mod`, and neither the `mod` nor anything in it carries an
   attribute but lint levels, `cfg`, test markers, documentation and derives of
   standard traits; and the file defines no `macro_rules!` macro and its code
   is ASCII with no raw identifier. Any other const argument leaves the fold
   unread (#20188). The literal is the const's value in the analyzed tree, also
   when the diff retunes the const.
   A plain name of any case also resolves to a `const` that an item brings
   into scope (#21740): a `const` of an enclosing block or of the module
   holding the test `fn`, or an explicit `use` (`as` included) there, or one
   glob of an enclosing block, whose path runs through inline `mod`s of the
   same file (`self::`, `super::`, or a `mod` of the block, the test's module,
   or the file through its one `use super::*;`). Edition 2015, the default
   when a manifest names none, starts a path such as `use k::x;` at the crate
   root, so a path that starts with a plain name is read only when every
   manifest at or above the file that declares a package is positively on
   edition 2018 or later, with no target of an older edition and no legacy
   `[project]` table, because the nearest manifest need not be the one that
   compiles the file. A name an `extern crate` binds in a block or
   module on the way is not read as a module. The innermost block that
   binds the name wins, an explicit item or import over a glob. The `const`
   must be an unattributed decimal literal that fits its type, every read of
   the name in the test `fn` must come to the same literal, and the `fn`
   invokes only standard assertion and formatting macros. A pattern binding of
   the name, a `static`, a computed or attributed `const`, a re-export, two
   globs in one block, a `crate::` path, an out-of-line `mod`, a path read or
   a macro input with a block or closure leaves the fold unread. Which item a
   name means can depend on the build configuration, so the lookup chooses
   nothing past a condition: a `cfg` other than `cfg(test)`, a `cfg_attr` or
   another unread attribute, inner ones other than documentation included, on
   the `fn`, on anything in it, on the test's module, or on a `mod`, `use` or
   `const` on the way leaves the fold unread, as does a path segment that both
   a `mod` and an import could name. A glob takes only a bare `pub` const, or
   one without a visibility from an enclosing module. A test `fn` with more
   than 256 reads of the name, or more than 256 names asked, is not read.
4. At every such call the owner folds to the same value under the current and
   the baseline body, while a grid of integer arguments (each parameter over
   `0, 1, 2, 3, 5, 6, 7, 10`, for two or three parameters; four take `0`, `1`
   and up to six spelled values (#21321), and more are not searched; a single-parameter
   owner also tries `16, 31, 64, 100, 255, 1000, 4096, 65536`, so a divisor or
   saturation point above ten still separates the versions; and up to eight
   integers that either body spells, or their neighbours, because
   `a > 0 && n > 50` and `a > 0 && n >= 50` differ only at 50, #21289) finds
   a call at which the two bodies fold to different values. An equivalent rewrite
   (`x * 3` to `3 * x`) has no such call and keeps today's reading: asking for
   a test that tells the versions apart would name one that cannot exist.
5. The workspace does not rebind `assert`, `debug_assert`, `assert_eq`,
   `assert_ne` or `matches` (the #10386 parser-backed binding scan). Both
   reasons read assertion macros and comparison tokens by name, and a
   rebound `assert!` may expand to an exact-value check its written relational tokens never
   show (`assert!(owner(3) > owner(1))` expanding to
   `assert_eq!(owner(3), 9)` distinguishes `2 * n` from `3 * n`), so a
   workspace that may rebind any of them keeps today's reading. A
   `#[macro_use] mod` that resolves to an indexed module imports the macro
   definitions already checked there. An unrelated definition permits the
   same-value reading. A replacement assertion, an unresolved module or an
   opaque include still prevents it (#17911).

The summary names the reason instead of one blanket wording (#10916): an
equality-only reading says every related test calls the owner with literal
inputs at which the changed expression and its baseline evaluate to the same
value; a reading that admitted a relational assertion says every related
test's assertions hold with the same truth value on the baseline and the
change, because the asserted inputs may still evaluate differently
(`backoff_ms(3, 100)` is 800 before and 2700 after).

A related test that never names the owner is ignored: a helper that calls the
owner would already make condition 2 fail. The reading only downgrades; a
fold that fails, overflows the declared width or meets a float, an unsupported
method or a `let` is not evaluable and changes nothing. It asks nothing of
the oracle's strength and is not a runtime claim.

#### A bare `bool` result (#21148)

An owner that returns `bool` without a wrapping constructor is folded at each
asserted input the same way as a wrapped boolean payload (#16400): only when
every parameter declares one shared integer width, which every intermediate
of the comparison must fit. `n % 10 == 0` changed to `n % 5 == 0` with
`for (input, want) in [(9, false), (10, true)] { assert_eq!(f(input), want); }`
passes on both versions and reads `weakly_exposed`; so do `for input in
[11, 6]`, `assert!(f(11) == false)` and `||` changed to `&&` tested at inputs
where both agree. One row at which the versions differ (`f(15)`) keeps
`exposed`. Parameters of two widths, a `bool` parameter, or no parameter
leave the result unread as before.

#### A returned struct or array literal (#20262)

The same reading also covers an owner whose tail is a struct or array literal
(a tuple holding one, or a shared `Some`/`Ok`/`Err` around one), for a
`return_value` probe and for a `field_construction` probe on a changed field.
Each leaf expression of the literal is folded as its own function, and an
equality assertion is compared only on the leaves its field and index
projection reads: `Row { total: a + b }` from `a - b` with
`assert_eq!(f(11, 0).total, 11)`, and `assert_eq!(v[0].total, 0)` when only
element 1 changed, both read weak. A bare `assert!(v.big)` is read the same
way. All of these keep the previous reading:

- the two versions differ anywhere in the literal outside its leaf
  expressions, compared token by token: a struct or variant path, a wrapper,
  field names or their order, the element count. `E::Debit { total: a - b }`
  changed to `E::Credit { total: a + b }` differs at every input. Items
  declared in the body (a `use` can rebind a path) must match too;
- the tail holds more than 32 leaf expressions (each leaf is folded as its own
  copy of the owner, so the cost grows with the square of the count), or an
  attribute;
- the parameters do not share one declared integer width, which is what bounds
  the leaf arithmetic;
- a functional update (`..rest`), a repeat array, or versions whose literals
  differ in shape;
- a leaf the assertion reads, or a leaf spelled differently between the
  versions, does not fold on both (all leaves, when the change sits ahead of
  the literal);
- a binding read in part is named anywhere but its `let` and the asserted
  operands, including an inline format capture (`{v}`, `{v:?}`) in any string
  of the test;
- a field or index is read off a call that wraps the owner call
  (`rev(f(11, 22))[0].total`): the wrapper may move the parts, so the part
  read is not known to be that part of the owner's literal. An unprojected
  wrapped call keeps the wrapper reading, since equal whole values stay equal
  through it;
- a field or index is read off an owner whose own tail wraps the literal in a
  call (`rev([Row { total: 0 }, Row { total: a + b }])`), for the same
  reason;
- a leaf holds arithmetic that is not built only of parameters, integer
  literals, parentheses, negation, `+ - * / %` and comparisons, or that names
  no parameter. Such a leaf's arithmetic may run at the field's own type,
  which the owner text does not name: `((if a == 0 { 255 } else { 1 }) + 1)
  * 0` in a `u8` field overflows whatever width `a` has;
- the assertion reads a part that agrees while another part differs, and the
  owner's signature or the changed text may name a type with a `Drop` impl
  that is not plain (the same reading as the repair-start rule): the
  destructor still sees the part the assertion does not read. A type name
  that starts outside ASCII counts as a type name, and a workspace that
  has a non-plain `Drop` on a type whose name starts with a lowercase letter
  or an underscore, or a source that does not parse, keeps the earlier
  reading, since that walk reads capitalised names only. A
  workspace that cannot be read keeps the earlier reading too.

#### A two-factor product pinned only at a zero factor (#19699)

Condition 4 leaves an equivalent rewrite alone, so `unit * qty` rewritten as
`qty * unit` kept its credit under `assert_eq!(order_cost(7, 0), 0)`. That
test says only that zero times anything is zero: `cargo test` still passes
with `qty / unit` in place of the product. The changed product therefore gets
weak infection evidence when all of these hold:

1. The probe is a `return_value` probe that carries its `before` text, and
   the changed text occurs exactly once in the owner's body. The same guards
   as the same-value reading apply: no other function calls the owner by
   name, and the workspace rebinds no integer type name or assertion macro.
2. The changed text and its `before` text are each `a * b`, where each side
   is a bare name or an integer literal. Two factors only: a longer product
   may overflow in an earlier step before the zero is read, and a call or a
   field as a factor may do anything.
3. One factor of both products is a parameter of the owner declared as a
   plain immutable name of a primitive integer type. The owner is a free
   function, no other pattern in it binds that name, and its body holds no
   macro call.
4. At least one related test names the owner, and every mention of the
   owner in the code of every such test is a call, bare or behind a plain
   module path, that passes a literal zero (`0`, `0u64`, `0x0`) for such a
   parameter. A method call, a turbofish, the owner used as a value, a
   wrong argument count, a zero behind a `let`, or a local `fn` or `let` with
   the owner's name leaves the reading unchanged. The other arguments are not
   read, so a loop variable or a helper call in their place does not matter.

Both versions are then zero at every call whatever the other factor is. The
summary says that every related test passes a literal zero for one factor of
the changed product, so no test input shows how the factors combine. One call
with both factors nonzero (`order_cost(7, 3)`) keeps the earlier reading. The
reading only downgrades and is not a runtime claim. Float products, bit
operators with an absorbing operand and `min`/`max` at a bound are not read.

Proof: `crates/ripr/tests/zero_factor_product_19699.rs` and the unit rows in
`value_contradiction/zero_factor/tests.rs`.

#### Integer widths in range-shaped tails (#17067)

A membership endpoint or match pattern fits the subject parameter’s declared
width. A match arm’s result fits the declared return width. For a range sum or
product the accumulator and the range elements share the return type. For a
count, a named endpoint or a literal suffix determines the element type, and
two unsuffixed literal endpoints default to `i32`. A cast of the count
constrains the result alone. An out-of-range literal leaves the fold unread
even under `#[allow(overflowing_literals)]`. Inclusive upper bounds are
checked before conversion to a half-open interval.

A verified one-line return edit between two otherwise identical literal
counts can establish equality without computing either count (#18534).
Both endpoints must convert to the same values in the same fixed-width
element type, and at least one written literal must overflow that type.
The direct assertion then gives weak infection evidence because the range
is identical for every call. A changed bound, inclusivity or result cast,
a named or computed endpoint, and an alternate prelude on the function's
module chain do not establish this equality. Comments, strings and sibling
module attributes do not affect the range comparison. The ordinary
input-dependent agreement still requires a
separating input elsewhere.

#### Zero supplied by a local binding or table (#17988)

For a single primitive integer parameter multiplied by a changed literal
factor, an exact equality assertion may supply its input through an immutable
local literal, unsuffixed integer arithmetic within the parameter's width,
or a constant scalar or tuple table. When all the
asserted inputs are zero, both versions return zero. An unread input such as
a call to a test helper receives weak infection credit when its assertion
compares the owner call itself with a literal zero and no other asserted
input distinguishes the versions. A zero expected of a wrapper around the
call says nothing about the product. Its evidence names the missing input rather than claiming the
versions returned equal values. An unread input asserted against any other
expected value keeps its existing reading, because a nonzero product cannot
hold at both factors. A table row that is not read stays weak whatever its
expected column holds. A known nonzero local or a
table containing a nonzero input keeps its existing reading, including when
another row supplies an unread input. The whole array must reach the loop. A
call in a row is admitted only when its same-scope helper takes no arguments
and has a literal tail with no statements. An earlier macro that may rebind
an immutable input leaves that input unread.

#### Through std methods and `format!` (#20337)

The integer fold reads no slice, text or `Option`, so a changed literal in a
std method argument kept `yes` whatever the input: `take(2)` raised to
`take(3)` under `assert_eq!(f(&[1]), vec![1])`, `replace('x', "")` changed to
`replace('y', "")` under `f("a")`, `{n:>3}` widened to `{n:>4}` under
`f(12345)`. When no reading above answers, the owner's body is run on the
values the test spells, once per version. The stage reads `weak`, with the
equal-value summary, when all of the following hold:

1. The owner is a free or associated function without a receiver, not `async`
   and without type parameters. Its parameters are integers up to 64 bits,
   `bool`, `char`, `str`, `String`, and slices, arrays, `Vec` or `Option` of
   those, by value or by shared reference. An array type keeps its length,
   which must be a literal. The return type decides what a bare `collect()`
   builds. A target other than `Vec` or `String` is compared by its items.
2. Its body is plain immutable `let` statements and a tail made of literals,
   comparisons, `Some`/`Ok`/`Err`, `String::from`, `vec!`, `format!`,
   one-parameter closures and a listed set of integer, `char`, text, slice,
   iterator and `Option` methods
   (`test_grip_evidence/value_contradiction/evaluated_std_call/methods.rs`),
   each only on a receiver std gives it to: `skip` on an iterator is read,
   `skip` on a slice is some trait's own and is not.
   At least one version calls a method or a macro: a change to a plain
   comparison or constant is left to the readings above.
   `format!` reads literal fill, alignment, sign, zero flag, width and
   precision, and the `x`, `X`, `o` and `b` types; not `{:?}`, `#` or a `$`
   width.
3. Every mention of the owner in the code of every related test that names it
   is a call whose arguments are literals, `vec!` or array expressions,
   listed conversions, or names one immutable `let` binds to such a value.
   A name that is a column of a constant-row `for` table is read once for each
   row (#21476).
   An attribute on any part of an argument or of the owner's body stops the
   reading, since `#[cfg]` can take that part out.
4. Both versions return the same value at each of those calls.
5. A sample input, built from the parameter types and from the lengths,
   characters and texts both versions spell, makes them return different
   values. An equivalent rewrite (`{:4}` to `{:>4}` for an integer) has none
   and keeps its reading. For a `collect` whose target is not read, the values
   must differ in a set or a map of the items too.
6. Neither the owner's file nor a file of those tests redefines a name the
   reading takes from std, uses `#[macro_use]`, or declares a trait with a
   method the owner's or the test's body calls.

A value that may panic or overflow, at any step of a `sum` or `product` too, a
float, a pointer-sized integer outside
the range a 32-bit target holds, and any other method or expression leave the
finding as it was. A trait from another file that gives a type a method std
already gives it is not looked for. Conditions 2 and 5 of the reading above
apply unchanged. Like the rest of this section, this only downgrades.

Proof: `crates/ripr/tests/std_call_change_20337.rs`, the unit rows in
`value_contradiction/evaluated_std_call/tests.rs`, and the
`invisible_change_iterator_take` and `invisible_change_format_width` fixtures.

#### Through one forwarding wrapper (#15034)

Condition 2 declines whenever another function holds the owner, because that
caller may feed the owner inputs the tests never write. One caller feeds the
owner only what the tests write: a forwarding wrapper. The owner's only holder
must be a free production function `w` whose whole body is one call
`owner(e1, .., en)`. Each `ei` is `w`'s own plain parameter or a closed integer
expression over those parameters and integer literals (`+ - * / %` and
parentheses). Nothing else may hold `w` (no function, test helper or
`macro_rules!` body). When the arguments are `w`'s parameters in declaration order, a test's `w(args)` is
`owner(args)` and the reading folds the owner as written. Otherwise each owner
parameter in the owner's body, the change and its baseline is replaced by its
argument expression, and the reading folds that composition at the test's
literal inputs. An owner body with a `let`, `match`, loop, closure, range,
nested `fn`, path or macro, or one that uses a name of `w`'s parameters for anything
but an owner parameter, declines that substitution. Every related test must
call `w`, and none may name the owner. The summary names the wrapper ("Every
related test calls `cash_total`, which passes its arguments straight to the
owner, ...", or "which computes the owner's arguments from its own").

`fn round_to_nickel(cents: u32) -> u32 { cents / 5 * 5 }` changed to
`(cents + 2) / 5 * 5`, reached through
`pub fn cash_total(cents: u32) -> u32 { round_to_nickel(cents) }`, reads
`weak` under `assert_eq!(cash_total(105), 105)`, since 105 gives 105 on both
versions. It stays `yes` under `assert_eq!(cash_total(103), 105)`. Through
`round_to_nickel(cents + 1)`, `cash_total(105)` hands the owner 106, where both
versions give 105, so it reads `weak`. `cash_total(103)` hands it 104, where
they give 100 and 105, so it stays `yes`. A wrapper that passes anything but a
closed integer expression (`owner(c.min(3))`, `owner(LIMIT)`,
`owner(c as u32)`), or is itself called by a function other than the further
wrapper described below, keeps today's reading. So does a wrapper whose name or the
owner's name is declared by another function anywhere in the index, a body
that is not a single expression (`return owner(c);`, a block, a statement), a
body holding a comment or a string or char literal, a generic signature, or a
receiver. So does any occurrence of the owner's or `w`'s name outside the
text of the owner, `w` and the related tests, other than on a single-line
plain unaliased `use`: a `static TOTAL: fn(u32) -> u32 = w;` or a `const`
could feed `w` an input the reading never sees, even on `w`'s own closing
line. Like the rest of this section, this only downgrades.

##### Fixed arguments, dropped parameters and more hops (#20135)

`fn weight(count: u32) -> u32 { 3 * count }`, changed from `2 * count` and
reached through `pub fn heavy(count: u32) -> u32 { weight(0) }`, read `exposed`
under `assert_eq!(heavy(5), 0)`, although both versions return 0 for 0 and the
test cannot fail. Four readings close it:

- **Fixed arguments.** When no argument reads a parameter of `w`, the owner
  receives one input whatever the tests write. The reading folds both versions
  at that input and does not need the shape of the assertions or of the
  callers of `w`. The summary names the call: "Every related test reaches the
  owner through `heavy`, which always calls `weight(0)`; ...". Through
  `weight(7)` the versions give 14 and 21, so it stays `yes`.
- **A dropped parameter.** `fn w(a, b) { owner(b) }` is read when `w` and the
  owner declare the same set of parameter types, because the fold reads integer
  widths off the declared parameters. With other types it keeps today's
  reading.
- **More hops.** When the one holder of `w` is itself a forwarding wrapper of
  `w`, the reading composes both, and so on outward. The chain ends at a
  wrapper that nothing holds, or at one that passes fixed arguments. No related
  test may name the owner or a wrapper inside the last one.
- **A hidden difference.** `weight(count - count)` gives the owner 0 at every
  input of `w`, so no input of `w` separates the versions. The small grid that
  tells a real change from an equivalent rewrite is therefore read on the owner
  itself as well. `count * 3` changed to `3 * count` still keeps today's reading.
- **A chain whose text explodes.** A wrapper that passes one parameter twice
  (`h1(n + n)`) doubles the composed body, so 24 such wrappers would write
  millions of copies. When the wrappers add more than 16 KiB to the owner's
  body (about 11 doublings), the inputs are not evaluated and infection reads
  `unknown`, also for a test whose input would separate the versions (#22021).

Each of these also folds an owner that calls a local helper (#18353, next
section) or spells a byte literal (#19705).

A second function that holds the owner or a passed-through wrapper still keeps
today's reading, even when no test calls it. So does a suffixed literal
(`weight(0u32)`), a `let` or a named constant in the wrapper; those read
`infection_unknown`.

#### Through a local helper call (#18353)

The fold used to stop at any call, so an owner whose change is invisible only
through a helper (`if inv(x) > 50 { x * 11 }` with `fn inv(x: u32) -> u32 {
100 - x }` under `assert_eq!(api(80), 0)`, or `id(w) * 11` at `w = 0`) kept
`yes` while the same shape without the helper read `weak`. This reading, and
its forwarding-wrapper form, now evaluates a bare call `name(a1, .., an)` by
folding the helper's own text at the folded argument values, under the
helper's own parameter and return widths. The call is read only when all of
the following hold, and any other shape keeps today's reading:

1. Exactly one function named `name` exists in the index. It is a
   module-level free production function with a body and no receiver, in the
   owner's file and in the same inline `mod` nesting, so the bare call
   resolves to it. Its header spells no generics, `async`, `unsafe` or
   `extern`. It is not the owner. Its attributes are only `inline`,
   `must_use`, `cold`, `track_caller`, `doc` or a lint level, so it carries no
   attribute macro that could rewrite its body and no `cfg` or `cfg_attr`
   attribute: a cfg-gated definition can be one arm of a pair whose other arm
   imports another function under the same name
   (`#[cfg(not(feature = "fast"))] use other::identity as inv;`), which the
   index holds no function for, so the one indexed body need not be the one
   that runs.
2. Every occurrence of `name` in the owner's body and in its baseline is a
   bare call: not a binding, a closure, a nested `fn`, a path, a method or a
   macro.
3. The helper's block names neither itself nor the owner. The helper fold
   reads no further helper (depth one), so a helper that calls anything does
   not fold.
4. Every helper parameter and its return type are recognized integer types.
   The return width equals the width the owner's fold holds its results to.
   Every argument folds to an integer inside its parameter's width, and the
   helper's body folds to an integer.

Only this withholding-only reading passes helpers to the fold. Every fold
that grants credit (the exact-input separation and unary-tail readings, the
contradiction verdicts and the relational truth reading) still stops at a
call.

#### A pin of the constant the replaced line returned (#21011)

`0` changed to `out` at the end of a summing loop, under
`assert_eq!(total(&[]), 0)`, read `exposed`. The old owner answered `0`
wherever it reached that line and its other lines did not change, so the
assertion passes on both versions.

When the diff replaces exactly the owner's tail line, or one line that is a
whole `return` statement, and the replaced line spells one constant, the
infection stage is `weak` if every use of the owner in the related tests
expects that same constant. The finding stays below `exposed`, its missing
check names the old constant, and its next step asks for an input whose result
differs. A constant is an integer, `bool` or string literal, `None`, an empty
`Vec` or `String` constructor, `Default::default()` where the declared return
type has one of those as its default, or `Some`, `Ok` or `Err` around one.
Where it is `Some` or `Ok` around one, `.unwrap()` or `.expect("..")` on the
owner's call expects the value inside: `assert_eq!(total(&[]).unwrap(), 0)`
agrees with a removed `Ok(0)`.

The reading only downgrades, and it is off when:

- a test expects another value, binds the result first, compares it with a
  name, or uses the owner outside such an assertion;
- a related test does not name the owner while another function calls it, since
  that test may run it unseen;
- a test that pins the constant also asserts something else, or calls anything
  but a constructor or a plain conversion, since that part may notice the edit;
- another function calls the owner, and a test that pins the constant calls a
  constructor or conversion that may be it, beside the pin or in its
  arguments. `Vec::new()`, `String::new()`, `String::from("..")`, a tuple
  struct or variant, and `to_string` or `to_owned` on a literal run no function
  of the workspace;
- the owner takes a `&mut` parameter or `&mut self`, since the new line may
  change what the caller holds;
- a related test is `#[should_panic]`;
- no test is seen calling the owner, so a call of that name may be another
  type's (`Some(x).is_some()` beside a changed `is_some` method);
- the new line is a constant too (`42` changed to `40 + 2` or to `43`): the
  value is the same, or every test that reaches the line notices;
- the replaced line is no constant, or sits in a closure, a nested function,
  or an `async`, `const` or `unsafe` block.

One limit remains. A second test that calls the owner only through a renamed
re-export (`pub use total::sum as other;` in the test file, then
`other(&[4])`) is not seen as a use of the owner, so its different expected
value does not switch the reading off. The finding then stays below `exposed`
although that test would notice the edit.

#### Receivers, tuple results and other changed syntax (#15272)

Three shapes passed identically on both versions and still read `exposed`.
`self.base * 2` changed to `self.base * 3` under
`assert_eq!(Acc { base: 0 }.double(), 0)`: a method was never folded.
`(a, a > 0)` changed to `(a, a >= 0)` under `assert_eq!(pair(5), (5, true))`:
a tuple is not an integer. `if a > b { a } else { b }` with its arms swapped
under `assert_eq!(largest(2, 2), 2)`: the probe is a `predicate`, which this
section never read, and the predicate lens credits `2, 2` as an input on the
`a > b` boundary.

Two readings close them. Both only downgrade.

- **The owner's result.** A method of a named self type that takes `self` or
  `&self` and uses it only as the base of plain field reads (`self.base`) is
  folded with each such field as an input. The test must call it as
  `Type { field: literal, .. }.name(args)`: a record literal of that self
  type, unqualified, each field the owner reads spelled with an integer
  expression the fold evaluates. A binding, a constructor call, a field
  shorthand, another type's literal, `&mut self`, `mut self`, a typed receiver
  (`self: Box<Self>`), `self.method()` or a `self` among a macro's
  tokens keeps today's reading (`self.0` did too until #19009, below). A tail that is a tuple of two or more
  components under a declared tuple return type of the same arity is folded
  one component at a time, each at its declared type. Condition 1's fold reads
  both this way; a receiver field counts as a parameter of condition 4's grid.
  Two tuples that differ are evidence that the versions differ somewhere and
  never that an assertion separates them.
- **Any one-line predicate or return-value change.** When the diff replaces
  exactly the probe's line inside the owner, the base-side item the diff
  establishes (the #14815 identity: same qualified path, unchanged first line
  and signature, not `cfg`-gated) is the current owner with that line
  restored, and no other definition can answer the owner's name, a credited
  infection reads `weak` if every mention of the owner in every related test
  is an asserted call at which the two versions fold to the same value while
  the grid separates them. The expected operand must be a constant: an integer
  expression, `true`/`false`, a plain string, or a tuple of those. The summary
  names one such call. Conditions 2 and 5 apply unchanged. This reading does
  not depend on what the changed text is, so it also covers a `return_value`
  change whose `before` text condition 1 cannot place.

The second reading also takes a path-qualified call (`app::cut(100)`, plain
identifier segments only), which read `exposed` where the imported `cut(100)`
read `weakly_exposed` (#20204): `if true` changed to `if price >= 100` under
`assert_eq!(app::cut(100), 1)` passes on both versions. The path itself is not
resolved, so such a call is only read as agreeing. One at which the versions
differ is left unread and grants nothing.

A one-line owner (`fn double(&self) -> u64 { self.base * 3 }`) changes its
own first line, so the second reading has no established base side for it;
the first still reads a `return_value` probe there. An equivalent rewrite
(`if x > 50 { 50 } else { x }` to `x >= 50`) keeps today's reading, as in
condition 4.

#### Tuple fields on a tuple-struct literal receiver (#19009)

`self.0 * 2` changed to `self.0 + 2` under
`assert_eq!(Unicode(2).doubled(), 4)` read `exposed`, although `2 * 2` and
`2 + 2` are both `4`. The #15272 receiver reading left `self.0` and a
`Type(2)` receiver unread.

A tuple field read (`self.0`) is now an input keyed by its position, and the
test may spell the receiver as `Type(literal, ..).name(args)`: the owner's
self type by its unqualified name, without generic arguments, each argument
an integer expression the fold evaluates. A binding, a constructor function,
a named value (`Unicode(n)`), a qualified path or another type's literal
keeps today's reading. The callee is matched by name: an owner that reads
`self.0` has a tuple-struct self type whose constructor is that name, and a
test scope that rebinds the name calls something other than the owner. Like
the record-literal reading, this one only downgrades: a receiver at which the
versions differ is left unread and grants nothing.

#### A receiver built by the type's own constructor fn (#18865)

`self.0 / 2` changed to `self.0 / 4` under
`assert_eq!(ByteSize::b(0).part(), 0)` read `exposed`, although `b` stores
`n + 1`, the receiver holds `1`, and both versions return `0` there. The
#19009 reading left a constructor call unread: the stored value is not in the
assertion. The issue's own case, a returned comparison (`self.0 == 0` changed
to `self.0 == 2` under `ByteSize::b(0).is_zero()`), has read `weakly_exposed`
since #16114 withheld a returned comparison pinned away from its boundary;
with this reading its infection stage also says that both versions agree at
the asserted receiver.

A receiver spelled `Type::name(literal, ..)` is now read when the owner's own
file establishes `name` as a constructor of the owner's self type, and the
receiver's fields are that constructor's tail folded at the call's arguments.
Established means all of:

- the self type is one tuple `struct` in the file, without generics, with no
  attribute on a field, and no enum, union, type alias or second struct of
  the name anywhere in the file;
- every inherent `impl` block of the type sits in the struct's own scope,
  without generics or attributes, and the owner is among their fns;
- `name` is an associated fn of those blocks with no receiver, generics,
  attributes or `async`, plainly named parameters, and no other fn of the
  blocks shares its name;
- its tail is `Self(..)` or `Type(..)` with one argument per field, and every
  statement ahead of the tail is a plain `let name = value;` (no pattern,
  `mut`, `ref` or `else`), with a declared type only when it is a primitive
  integer type;
- the file rebinds no primitive integer type name.

Each binding is folded in order and its name then stands for that value. A
binding the fold does not read removes its name, so a later expression that
uses it is unread rather than read at an outer value. A binding without a
declared type is held to the narrowest width any parameter or field declares,
since its inferred type is not read. Each field is folded at its declared
integer type; a field of another type is left out, and an owner that reads it
stays unread.

A helper call, an early `return`, any other statement, a `cfg`-gated
constructor, a generic constructor, a qualified call (`crate::Type::name(..)`),
a generic call (`Type::name::<u8>(..)`), a non-literal argument or a free fn
returning the type keeps today's reading. Like the literal-receiver readings,
this one only downgrades: a constructed receiver at which the versions differ
is left unread and grants nothing.

### A partly changed struct literal confirms only through its changed fields (#10916)

A probe on a returned struct literal (`Request { url: self.url, timeout_ms:
self.timeout_ms.unwrap_or(3_000) }`) confirms observation and discrimination
through tokens of the whole literal, so an assertion on an untouched field
(`assert_eq!(build().url, ..)`) used to credit a change that only moved
`timeout_ms`. When the probe carries its `before` text and the baseline and
the current literal are the same struct literal (the same type or variant
path, the same field names in the same order, no `..base` spread) with a
proper, non-empty subset of the initializers differing (compared by non-trivia
tokens, so formatting and comments are not a change while whitespace inside a
string literal is), the confirming tokens and the builder-override fields
(RIPR-SPEC-0040, #6613) are those fields' names and initializer text alone.
A test that reads the changed default keeps the credit; one that sets the
field through a verified setter before reading it does not. Any other shape
(no `before`, a different path or field list, a spread, every field changed,
a non-literal) keeps today's reading. The rule only downgrades and is not a
runtime claim.

When the one changed field (#21142) is written `value.unwrap_or(K)` and only the literal
`K` changed, an `assert_eq!` that reads that field and expects a literal equal
to neither `K` does not confirm the change. The field held the expected value on
the old version, so the default was not used and both versions return it. This
holds however the input was built, and also when the changed field is on a line
of its own. An assertion that expects the old or the new default keeps the
credit.

The tests are `crates/ripr/tests/untaken_field_default.rs`.

### A bare import of a sibling module is the crate's own path (#21161)

The same-name import gate refuses a name that a test's file imports from a path
outside the crate. In a file under `src/`, a top-level `use enc::f;` whose first
segment is a module declared at the top level of the same file (`mod enc;`) is
read as `use self::enc::f;`, which is the same path. So tests in `lib.rs` that
reach the function through `mod enc; pub use enc::f;` earn the credit the
`self::` spelling earns. The pin on a bare call follows the same path into the
child module, unless the file also imports from `::enc` or the crate root has a
second module of that name. The other identity checks are unchanged: a same-named
item of another module earns nothing. A file outside `src/` keeps the refusal,
because `mod common; use common::f;` in `tests/it.rs` names the test crate's own
item.

The tests are `crates/ripr/tests/sibling_module_import.rs`.

### A returned bare comparison is read at its boundary (#9094)

A `return_value` probe whose changed expression is one bare relational
comparison (`x > 101` against `x > 100`, no `&&`/`||`) is the same changed
predicate a `predicate` probe on that line reads. When the predicate lens
resolves a missing equality-boundary discriminator for it and its infection
reading is `weak`, the return-value finding takes that discriminator and that
infection reading instead of crediting `yes`, so inputs far from the threshold
(`thr(50)`, `thr(500)`) never read `exposed`. A boundary the lens cannot read
(`unresolved`), a compound expression, a non-comparison return value and an
operator change (`x == 100` to `x > 101`, where an off-boundary input can
separate the versions) keep their previous reading: the rule only downgrades and is not a runtime claim.

An explicit `return x > 101;` is the same returned comparison as the tail form:
the leading `return ` and trailing `;` are dropped from the changed and prior
text before boundary extraction (#9116). Only a top-level comparison normalises;
a comparison nested in a call, index, turbofish (`x.parse::<i32>() > 5`) or
compound value keeps the return-value reading.

When only the integer-literal threshold (or, for `==`/`!=`, the literal) of the compared owner parameter moves
by more than one (`x > 100` to `x > 102`), an observed exact input of that
parameter that separates the old and new comparison (`thr(101)`: true before,
false after) is a discriminator even though it equals neither threshold, so the
equality-boundary gap is not borrowed and the reading stays as it was (#9147).
The check only ever removes a downgrade: it declines, and the gap stays, for a
suffixed or computed literal, a non-parameter or reversed left operand, a
non-integer input or an operator-family change it cannot evaluate. Inputs on
the same side of both thresholds keep the gap.

The intermediate-input reading also declines when the owner may compare a value other than the caller's: any occurrence of the parameter name in the body before the compared line (a `let`, pattern, `for`, `if let`, `match` arm or closure binding, or any other use), a binding form beside it on the compared line, a `mut` binding or borrow of it, or any assignment to it (`x += 5`). The gap stays in those cases (#9147).

An operand that merely name-matches an owner parameter is that parameter's
observed value only while the owner leaves the name alone (#9197). When the
owner rebinds or mutates the name on or before the compared line (`let x`,
`let mut x`, `x += ..`, `x = ..`, destructuring assignment `(x, y) = ..`,
`&mut x`, a `for`, `let` or `if let` pattern, a closure parameter list, a
match-arm pattern before its own `=>`, or a `matches!` line that mentions it),
the equality-boundary path withholds the credit and never lists the caller's
values as the operand's observed values. When the withheld credit is the only
thing that would have satisfied the boundary (the input equals the threshold
only by name), the boundary is unresolved with a rebound-operand reason rather
than a named missing equality value, because no input can satisfy a repair for
a value ripr cannot see: the predicate reads infection-unknown and a returned
comparison keeps its prior reading. Where no credit was at stake the existing
reading is unchanged. The scan is deliberately over-eager (it does not prove
scope, and a bare arm re-binding the scrutinee's own name is declined too), so
it only ever removes a credit; a field access, path segment, comparison, the
scrutinee of a one-line `match`, a use in an earlier arm's result or an
unrelated local keeps it.
One verdict-corpus row moves from credited to limited, inside its acceptable
verdicts and abstained rather than actionable: `strsim-sorensen-dice-equal`
(`if b == a` follows `let a: String = a.chars().filter(..).collect()`, so `a` is
a rebound local, not the passed argument). A bare first-arm binder of the
scrutinee's own name (`match n { n if 0 > n => .. }`, `grid-match-guard`) binds the
same value and keeps its credit.

Only unqualified owner calls supply separating inputs: a module-qualified or method call of the same name (`rival::thr(101)`) may be another function and is never counted by this path, and helper-transferred rows are not read (#9147). The shared producer's resolver (#9218, below) is more permissive for equality-boundary inputs; this path keeps its stricter rule.

The shared owner call-value producer (`call_values_for_owner`, including
helper-entry rows) admits a free call only when the shared call identity
resolves it to the owner (#9218, #10046). Bare calls resolve through lexical
imports as well as qualified paths. Workspace sibling functions with the same
name cannot lend arguments merely because the owner has no same-package rival:
the owner-alone identity still verifies the test's imports and workspace crate
names. Qualified paths retain the existing module, crate-alias and verified
owner re-export reading; type paths and methods retain their separate handling.

A path through another workspace member's re-export names the owner too
(#15911). The shared call identity reads the library root of each member that
the test's crate imports and that depends on the owner's library through
exactly one `[dependencies]` name. Two top-level shapes count: `pub use
owner_crate::module::owner;`, when `module` is the owner's own module, makes
`member::owner(..)` and `use member::owner;` the owner; `pub use owner_crate;`
or `pub use owner_crate as name;` makes `member::name` the owner's crate root
wherever a crate name is read. The reading is one hop of bounded syntax and
grants nothing when it cannot be that narrow: a root holding any glob `use`, an
`extern crate` item, or a module or import that rebinds the dependency's name;
a `cfg`-gated, `::`-anchored or restricted-visibility `use`; an item leaf that
is renamed; a name more than one `use` binds; a glob import of the member in
the test; and a re-export that reaches the owner through a second member. Those
keep the earlier reading. In the test, a `mod` or rebinding of the member's name
in any enclosing scope makes the path that module's, never the member's, and an
imported path through a crate re-export names the owner only when the rest of
the path is exactly the owner's module. A unit test inside the re-exporting
package's own targets is not read through that package's library. Tests: `crates/ripr/tests/member_reexport_owner_call.rs`.

Bare calls also consult memoized local pattern-binding facts at the captured
call's file-absolute line. A local function pointer, closure, uninitialized
binding later assigned a callable, or a loop/match/closure parameter cannot
borrow an imported owner's identity. Raw identifiers share the normalized name.
Bindings in another nested scope or on the same line as their initializer may
conservatively withhold credit; this bounded scan does not model block lifetimes.
A call before a later binding and a qualified owner call retain their reading.
Withheld identity remains unknown, never a named missing-boundary gap.
Grouped re-exports recurse through syntax-tree use groups, including nested
`crate::{internal::{thr}}` leaves. A leading `::` belongs only to its leaf and
descendants; an unrelated absolute sibling cannot invalidate a local owner leaf.
Renames are read from syntax, including intervening newlines and `as _`, and never
turn into unrenamed owner credit. A `cfg`/`cfg_attr`-gated use remains a possible
binding that cannot establish owner credit, so it cannot silently reveal an owner
glob underneath it (#10047). The nested positive and dependency-glob, renamed-leaf
and cfg controls are pinned in `returned_comparison_boundary` and the
`rust_nested_use_*` fixtures; the conservative fixtures also join RIPR-SPEC-0108.
These controls assert the infection-stage boundary summary and presence or absence
of the exact `x == 101` input row, independently of final gap admission. The
three non-owner fixtures (`rust_nested_use_cfg`, `rust_nested_use_dependency_alias`,
`rust_nested_use_dependency_glob`) classify their return-value findings
`infection_unknown`, because call identity does not resolve to the owner;
`rust_nested_use_owner` resolves the owner call, so its return-value finding reads
`weakly_exposed` (#14940). The fixtures use direct calls,
not function values.

Accepted tradeoff: a genuine owner call spelled through a path ripr cannot resolve is declined, so its input is not read and a missing-equality gap can stay open although a test exercises the boundary. That direction was chosen because crediting an unresolved qualified call lets another function's input suppress the gap and reads `Exposed` wrongly. The filter covers the direct owner calls and the helper-transferred entry rows (`chain_entry_rows`). The computed-input continuation (`computed_input_parameters`) applies the same admission (below). It does not cover the adaptor element-run reader (`sequence_runs`): dropping only some of its calls could remove the discriminating element and create an actionable gap. For a qualified call, the re-export fallback reads only the owner crate target's own module file (a `main.rs`, `src/bin` or `tests` file is another crate) and only from a top-level `pub use` item whose leaf is not renamed; a `use` inside a nested module binds there and never counts.

For a bare call imported directly from another package's library, the import
must reach the changed function. For example, `use pricing_core::sub::discount;`
can reach the root function through `sub`'s `pub use super::discount;`.
If `sub` exports `other as discount`, the same assertion supplies no boundary
input for the changed function. Conditional alternatives leave the binding
unresolved (#16561).

`computed_input_parameters` uses the same admission for direct owner calls and
helper-entry calls, and its entry-row precondition uses `chain_entry_rows`.
A refused call supplies neither an exact owner row nor a computed-owner
parameter. When no admitted discriminator resolves the boundary, withheld call
identity is `infection_unknown`, never a fabricated missing-equality gap.
Returned comparisons retain the same unresolved boundary reason as predicates.
An admitted exact boundary input still supplies the discriminator. The adaptor
element-run reader (`sequence_runs`) is unchanged.

### A body that is one constant (#21004)

`fn count(s: &str) -> usize { 0 }` returns 0 for every input, so
`assert_eq!(count("b"), 0)` holds on the new version whatever the old one
returned. When the whole new body is one constant and the test expects that
constant, the pin is credited as `exposed` only if ripr reads that the old
version returns something else there:

- the old body is a different constant (`10` to `20`),
- the old body builds the other side of the `Option` or `Result`, with no `?`
  or `return` inside, a macro's arguments included (`Err(..)` to `Ok(())`), or
- one line changed, and both versions are evaluated at the test's literal
  arguments and differ (`x + 1` to `0` at 4). An old body that only
  wraps an argument, or takes the length of one that is a text, is read too:
  `Some(s.len())` gave `Some(3)` for `n("abc")`.

A constant is an integer, float, `bool`, `char` or string literal, `None`, `()`,
an empty `String`, a list of constants, or one of these inside `Some`, `Ok` or `Err`.
`Default::default()` is read through the declared return type, and
`usize::default()` through its own path (#21207). The default of a type ripr
does not know, such as `Config` or `HashMap`, equals another spelling of a
default (`Config::default()`, `HashMap::new()`) and is never read as different
from a constant.
`"x".into()`, `.to_string()`, `.to_owned()`, `String::from` and
`Cow::Borrowed` keep the text they are given. An expected value ripr does not
read as a constant keeps its earlier reading, except a local that the test
binds once to one.

A function that the diff adds has no old body, so a test of it keeps its
credit.

This holds an existing test to have passed before the change. A test that the
same diff adds or edits may well have failed before, so it keeps its credit. So
does a test that calls a test helper the diff edits: a function of a test
module in the test's own file, or one in a directory below its `tests/`
(`tests/common/mod.rs`).

The tests are `crates/ripr/tests/constant_body_pin.rs`.

The constant also decides a side check of the owner's own call (#21084).
`assert!(find("a").is_some())` fails for every input when the whole new body is
`None`, so an unconditional assertion of that form is credited as `exposed`.
The checks are `is_some`, `is_none`, `is_ok` and `is_err`, and `is_empty` on a
returned `String`, `&str`, `Cow`, `Vec` or slice, each plain or negated and
alone in the `assert!`. When the constant makes the check hold, or a workspace
trait or a workspace type named like the std one has a method of that name,
nothing is credited.

A whole body that is `true` or `false` is the returned value, so
`assert!(owner(..))` against `false` and `assert!(!owner(..))` against `true`
are credited by the same rule, and by the pin rules for a returned `bool`. When
no plain `mod` declaration leads to the owner's file, or a macro may declare a
module in its place, the test may run another function and propagation stays
unknown.

The tests are `crates/ripr/tests/constant_side_check.rs`.

### A test that a check function succeeds (#22844)

`Ok(())` and `Some(())` hold no value beside the success. Where the changed
line returns one of them and every other exit of the owner is an error (or
`None`), these unconditional checks of the owner's own call read as
`assert_eq!(check("abc"), Ok(()))` and take each of its gates:

- `assert!(check("abc").is_ok())`, `assert!(!check("abc").is_err())`;
- `assert!(matches!(check("abc"), Ok(())))`, also with `Ok(_)`;
- `check("abc").unwrap();` and `check("abc").expect("..");` as a statement;
- the same on `let got = check("abc");` when only assertions use `got`;
- `is_some`, `is_none` and `Some(_)` for an `Option<()>`.

There are only two outcomes, so an old version often succeeded at the test's
input too (`save(x)` to `save(x)?; Ok(())`). The reading needs an owner that the
diff adds, or a diff whose one change in the owner replaces `Err(..)` (or
`None`) with the success. In any other diff `assert_eq!(check("abc"), Ok(()))`
is not credited either, unless the diff edits that test. With a second success
in the owner, or a check inside a closure, branch or `catch_unwind`, nothing is
credited.

A statement that ends in `?` gives no credit, as before.

The tests are `crates/ripr/tests/unit_success_check.rs`.

### A deleted early return that gives the remaining tail's value (#14936)

Deleting `if x == 0 { return Vec::new(); }` from a function whose remaining
body is `vec![]` changes nothing an assertion on the owner's return can see:
every input the guard took returned an empty vector on the base side and
returns the candidate's `vec![]` now. A removed-only `return_value` probe on
the deleted line therefore reads its discriminate stage `weak`
(`deleted_guard_same_value`) instead of crediting an exact pin, and the
finding is not `exposed`, when all of the following hold; every unmet
condition keeps today's reading:

1. The shared owner `verified_base_owner` verifies the base-side item and
   reports no gate.
2. The deleted line is the base body's first statement, an `if` with no
   `else` whose block is exactly one `return <constant>`, and it is the
   removed line the probe stands on.
3. The candidate body is one tail expression with no statement and no
   attribute, and it folds to a constant.
4. The two constants fold to the same value with the #14852 folder, which
   for this reading also takes a bare `Vec::new()` or `String::new()` as the
   empty value.

The reading only withholds credit, so it does not refuse a possibly rebound
`vec!`. It also does not read the guard's condition: a condition with a side
effect or a possible panic could still be observed by a state or
`should_panic` test, but the demoted oracle is the return-value pin, which
cannot see that difference. "Remaining tail" here means the candidate's
constant tail, which the same diff may also have changed; that change has
its own probe. A deleted guard whose remaining tail returns a different constant
(`vec![9]`) keeps its credit. The fixture is
`fixtures/rust_deleted_guard_same_value`.

### An undeclared `src/` file is no possible owner (#18314)

A `.rs` file under a crate's `src/` that no `mod` declaration or `#[path]`
attribute mounts, and that is not a Cargo target root (a recognized or
manifest-declared root, `src/bin/*`, `build.rs`, an example, bench or test),
is compiled into no crate. Its execution context is just itself, so
`TargetRoots::roots` answers no placement. The two scans that read "no
placement" as "may be compiled into any crate" (`may_belong`, which feeds the
macro-hiding and root-rebinding scans, and the library export summary of
`library_may_export_other`) now skip such a file, so a stray or empty file
no longer withholds a cross-crate type-path pin's credit.

An entry of a `members = ["crates/*"]` glob that is no directory, such as
`crates/README.md`, is no member, as in Cargo, and keeps no file unplaced
(#23284).

The skip fails closed. Every case below keeps the file a possible owner:
placement disabled for the workspace (an unresolved or dynamic `include!`,
a `#[path]` the index cannot resolve, a lexical-fallback file, an unindexed
member that may mount it), a file an unindexed member mounts, an `include!`
fragment or parent, any `include!` the include pass could not place (one
nested in an inline module or fn body), any parsed `mod name;` or literal
`#[path]` whose child file the index does not hold (a module under a directory
discovery skips, such as `node_modules`, or a symlink, that may mount
further files), and any file in the
workspace holding an inner
`#![path]`, a `cfg_attr(.., path = ..)`, or a `mod name;` the module index
did not parse (the file holds more lexical `mod name;` than parsed module
declarations, as inside a `cfg_if!`, an external `items!` or a `macro_rules!`
body; a workspace-wide fallback, not per file). A file a `mod`, a `#[path]` or a nested
`mod a { mod b; }` mounts has a module edge and keeps its root, so a mounted
file that declares the owner's name still withholds credit. Tests:
`crates/ripr/tests/orphan_src_file_owner_pin.rs`.

Known limit: a macro that mounts files without spelling `mod name;` in the
source ripr reads (an external `x::mods!(zz)`, or a directory-mounting proc
macro such as `automod::dir!`) is not detected, so a file it mounts reads as
an orphan. A nested inline `mod a { mod b; }` anywhere in the workspace
counts as an unparsed lexical `mod name;` and turns the skip off for the
whole workspace, as does any `mod name;` whose file does not exist (a
platform-gated module missing from this checkout): a recall loss, never a
false credit. A file whose nearest package manifest does not read or parse
also stays a possible owner, since its `[lib] path` and target entries are
unknown.

## Through a same-file integer helper (#19142)

`assert_eq!(inc(weight(4)), 13)` beside `fn inc(x: i32) -> i32 { x + 1 }`
is red on the old `input * 2` and green on the new `input * 3`, but the owner
pin reads a bare owner call, so the helper used to leave the finding
`weakly_exposed` (`observation_unconfirmed`). The pin now reads one helper
around the bare owner call under the same typed closed subset as the
neither-version check (#12716), and only when every condition holds; each
unmet condition keeps today's reading:

1. The probe is a plain-tail integer owner called by its bare name and both
   of its versions are read by the closed subset (`ClosedChange`).
2. The assertion is the test's own `assert_eq!` (`debug_assert_eq!`,
   `assert_ne!` and every other macro keep their reading), one operand is
   exactly `helper(owner(<decimal literals>))` and the other a plain literal,
   in either order. The wrapped call is the only mention of the helper name
   and the only mention of the owner name in the whole test body (comments and
   strings masked, whole words): a second assertion, a `let` or a discard that
   names either keeps today's reading, because no other assertion is read
   through the helper.
3. `helper` is the only function of that name in the workspace; it is a free
   plain `fn` with a body in the test's own file and inline module. Read from
   the parsed syntax tree: not `unsafe`, `async`, `extern` or `default`
   (`const fn` is allowed), no generics or `where`; one by-name parameter
   whose type text equals the owner's declared return type on both owner
   versions, and the helper's return type is that same bare integer, one of
   `u8`..`u64`, `i8`..`i64`; every outer attribute on it, wherever it sits and
   however many share a line, is `inline`, `must_use`, `allow`, `warn`, `deny`
   or `doc` (a `cfg` or `cfg_attr` may hide another body); every enclosing
   module carries no attribute other than `#[cfg(test)]` (a doc comment is
   not an attribute). The file binds no integer type name
   and glob-imports nothing but its parent (`type u32 = u8;` changes the
   width); the shared same-file call identity settles the bare call on it; and
   the test body mentions the name only as bare calls (no binding, closure,
   nested `fn`, path or method).
4. The closed subset reads the helper itself: one integer parameter, guards
   and an integer tail, no call, loop, panic or method, and no overflow or
   division by zero on either input.
5. The helper maps the two versions' owner values to two different plain
   integers, and the literal is one of them, so the assertion passes on one
   version and fails on the other. The bare call is credited on either
   version's value in the same way (`assert_eq!(weight(4), 8)` and `12` both
   read `exposed`); the helper reading mirrors that and adds the difference
   requirement, since a helper can collapse the versions (`x / 100`, `x % 4`,
   a constant, `weight(0)` at an absorbing input).

The literal is then restated as the owner-level value that produces it, and
the bare-call identity, shadowing, import, expected-operand and
self-comparison gates run on that restated pin. The bare path's
cross-assertion neither-version check does not see a helper-wrapped assertion,
which is why condition 2 requires the single mention instead. A helper the
subset cannot read, a second assertion or `let` naming the helper or owner, a
helper whose parameter or return type differs from the owner's return type, an
`unsafe`/`async` helper, a helper with a `cfg` attribute, a second helper level
(`inc(inc(weight(4)))`), a two-argument helper, `weight(4).inc()`,
`assert!(inc(weight(4)) == 13)`, a helper in a parent module reached through a
glob and a helper another module imports by name all keep `weakly_exposed`.
The tests are `crates/ripr/tests/owner_pin_helper_wrapped_call.rs`.

### An operator that is neutral at a zero state local (#20727)

`idx * 64` and `idx / 64` agree when `idx` is 0. ripr compares the two
versions at a test's literal inputs, but it cannot read a local that the owner
binds from `self` (`let (idx, block) = self.blocks.iter().enumerate()...`). An
exact pin there passes on both versions when the state gives 0, so it is not
credited as `exposed`.

This applies when the whole change is one operator, both operators agree at a
zero operand, and that operand is such a local: the left operand of `*`, `/`
and `%`, the right operand of `+` and `-`, and either operand of `<<` and `>>`.
An operand that is zero when the local is zero counts too: a product with the
local as a factor (`max - idx * 64`), or the local behind a cast. Any other
operand keeps its earlier reading, including a literal, a parameter
and a local the owner binds without `self`.

The pin keeps its credit when the test shows that the local is not zero:

- the changed expression is the whole returned value (or the payload of a
  returned `Some` or `Ok`), and at zero it would be another number than the
  test expects: `idx * 64` pinned to 192, or `100 + idx` pinned to 105. A
  parameter is read as the number the method call passes for it, unless the
  body can give its name another value: `x + n` pinned to 13 by `b.off(10)`,
  which a zero would make 10; or
- the local is a plain copy of a field (`let idx = self.idx;`, or
  `let St { idx, .. } = self;`), and the test calls the method on a struct
  literal that gives the field a non-zero number.

The tests are `crates/ripr/tests/neutral_state_operand_pin.rs`.

### The operand reads a wrapper's result (#20202)

`fn checkout(price: u32) -> u32 { discount(price) }` returns `discount`'s
result unchanged, so `assert_eq!(checkout(100).min(1), 1)` says no more about
`discount` than `assert_eq!(discount(100).min(1), 1)` does. Both are
`weakly_exposed` when `discount(100)` moves from 100 to 90.

The operand's syntax tree is evaluated once per version, starting from its one
call of the owner or of a function that forwards the owner's result. Every
integer keeps its own type, so a cast, `to_string().len()` and
`std::cmp::min(..)` are read as well as the methods below. A test local is
read through its `let` when the test binds that name once, immutably, before
the assertion. If an expression around the call has one value on both versions
while the call has two, nothing outside that expression can tell the versions
apart, and the assertion is not an exact observation. A local that hides the
change decides only when no other call stands beside it: `low + checkout(100)`
still shows the change.

Types and standard functions are read by their spelling, so no answer is given
when the test's, the owner's or a wrapper's file declares or imports something
under such a name (`type u8 = u16;`, `mod std { .. }`, `fn Some(..)`).

A call whose own value is not evaluated counts as two different values, so an
expression that drops it is still read: `Some(checkout(n)).is_some()`, another
element of a tuple or an array, `{ checkout(n); 7 }`, and a helper that never
reads its argument.

Credit is withheld only where the value is shown to be gone. An operand that
is not read keeps its credit, and so does one that differs between the
versions (`checkout(100).min(95)`, `u32::max(checkout(100), 95)`,
`[checkout(100), 1][0]`), including where the owner-value reading cannot
follow the owner's own call through the same shape.

A call written with its path (`shop::discount(100).min(1)`,
`shop::checkout(100).min(1)`) reads like the imported call (#20208). Every
segment has to be a plain name: a generic argument or `<Shop as Deal>::` is
not read. The path is not resolved. A test of another function with the same
name earns no credit for this owner, so reading it as masked takes none away.

The wrapper reading applies only to a chain whose every hop returns the inner
call's result, and only to an assertion that does not name the owner. It only
withholds credit.

These shapes still read `exposed` although the assertion passes on both
versions, through a wrapper and on the owner alike: a call whose argument is a
loop variable (`for p in [100] { assert_eq!(checkout(p).min(1), 1) }`), and a
method from a trait the test declares. Five shapes are not read for a wrapper's
result and keep its credit: an element of a `vec!`, the length of an array, a
range's `contains`, a closure passed to `Some(..).map`, and a helper with
several parameters.

Every expression between the call and the one that drops it has to be read,
since one that is not may panic on one version only:
`{ let _ = 95 - checkout(100); 7 }` keeps its credit. So does a call the
evaluation reads but finds no value for, such as an owner that underflows.

The tests are `crates/ripr/tests/masked_wrapper_operand.rs`.

### The operand reads a string, vector, `Option` or `Result` (#20307)

`if n >= 10 { vec!["bulk", "free-ship"] } else { vec!["std", "paid-ship"] }`
returns two elements either way, so `assert_eq!(tiers(10).len(), 2)` passes
whichever branch the changed comparison picks. The finding reads
`weakly_exposed`. `tiers(10)[0]` and the whole vector differ between the
branches and keep `exposed`.

When the owner does not return one integer or `bool`, the evaluation above runs
its body on the call's arguments, once per version. It reads immutable `let`s,
`if` statements that return, a `match` on literals, and a tail expression. The parameters have to be
integers, `bool`, `&str` or `String`. The values it holds are string and
character literals, `vec![..]`, `Some`, `None`, `Ok`, `Err`, and a constant or
unit variant spelled with a path.

It reads `len`, `is_empty`, `chars`, `count`, `contains`, `starts_with`,
`ends_with`, ASCII case mapping, `first`, `last`, an index, `is_some`,
`is_none`, `is_ok`, `is_err`, `ok`, `or`, `unwrap`, `expect`, `unwrap_or`,
`unwrap_or_default`, and `unwrap_or_else` with a closure that is one literal.
A file that declares or imports its own `None`, `Ok`, `Err`, `String`, `Vec`
or `vec!` gets no answer; an import from the standard library is not its own.

A body or an operand that is not read keeps its credit. These still read
`exposed` although the assertion passes on both versions: a comparison with a
named constant (`n >= LIMIT`), a `format!` tail or one that matches on more than
literals, a method owner, `map_or`, and `u8::try_from(..).is_ok()`.

The tests are `crates/ripr/tests/equal_branch_projection_20307.rs`.

#### One part of a list or text (#21523)

`vec![7]` and `vec![7, 1]` share their first element, so
`assert_eq!(list(5).get(0), Some(&7))` passes on both versions and the finding
reads `weakly_exposed`. `list(5).get(1)` differs and keeps `exposed`, and so
does a test that also compares the whole list or its length.

The reads are `get` and `nth` with a position, `next`, `min`, `max`, a range
index (`[..1]`), `bytes`, `as_bytes`, `lines`, `split`, `find` and `rfind`. An
index or a range past the end has no value, because it may panic on one version
only. `get(&key)` looks up a key and is not read as a position.

#### Branches that give one value at the boundary (#22524)

`if n >= 5 { Some(n) } else { Some(5) }` returns `Some(5)` for 5 on either
side of the changed comparison, so `assert_eq!(part(5), Some(5))` cannot notice
the change and the finding reads `weakly_exposed`. The same holds for an array,
whose `len` never depends on the branch, and for a local that the assertion
reads twice (`let r = part(5); assert_eq!(r * r, 9)` with -3 and 3). When one
read of the local hides the change and another shows it, as in
`r.abs() + r`, the credit stays.

The tests for both parts are `crates/ripr/tests/part_read_21523.rs`.

### A returned text another input also gives (#20831)

`if n == 0 { return "0s"; }` changed to `return "0sec";` read `exposed` beside
`assert_eq!(f(3), "0sec")`, because the assertion and the changed line share
the text. `f(3)` returns `"0sec"` from the tail on both versions.

For a changed returned value the evaluation above also refuses an assertion
when each compared operand is read and has one value on both versions. Several
calls of the owner are read together. An operand that is not read (a named
constant as the input, a loop variable, a tail with an unread call) keeps its
credit, and so does an assertion whose call takes the changed exit.

This reading is asked of a finding that is otherwise `exposed`, and it needs
all of these:

- At least one assertion of the related tests calls the owner, and every such
  assertion has one value on both versions. An assertion on the owner that is
  not read keeps the credit, since it may notice the change.
- The related tests do nothing else with what the owner returns. A test that
  checks it by hand keeps the credit: `if f(0) != "0sec" { panic!(..) }`, a
  `match` or `let .. else` on it, `f(0).unwrap();`.
- No test in these files runs the owner by another way: a helper that calls it,
  another function that uses its result, a renaming import, or a value that
  holds the function. Such a test may notice the change.
- No test in another file does so either, and no test of these files does it
  through another file. The other files are searched for the owner's name and
  the names of its callers. A parameter, an earlier `let` or a field of that name
  is not the owner, and a private function of another file is not a caller. More
  than 64 such files, or one that does not parse, keep the credit.
- Some other input gives the owner two values. The versions are run on up to
  512 inputs made from the numbers and texts that the code and its tests spell.
  A rewrite such as `2 * n` for `n * 2` has none, so the test that pins its
  value keeps `exposed`.

The body may also end in a `match` whose patterns are literals, `|` and `_`.

The tests are `crates/ripr/tests/string_exit_other_input_20831.rs`.

### Other forms of a returned value both versions agree on (#20956)

`format!("v{}", n * 2)` changed to `format!("v{}", n + 2)` returns `"v4"` for 2
on both versions, so `assert_eq!(label(2), "v4")` reads `weakly_exposed`. The
evaluation above also reads:

- `format!` with `{}` and `{name}` placeholders;
- a tuple struct or a variant with fields, by its path and its fields;
- a changed `match` arm, and an owner that returns a plain number;
- `f64` and `f32` values: casts, `+ - * /`, comparisons and exact rounding;
- `sum()` and `product()` of integers that are not negative, and `map`,
  `filter`, `any`, `all` and `collect` over a slice, an array or a vector, with
  a closure of one name;
- `rev`, `skip`, `take`, `first` and `last` of those, and the `trim` methods of
  ASCII text.

A width, a precision or `{:?}` in `format!`, and arithmetic between two float
literals without a type, are not read, so the finding keeps its credit. A method
and a function with a `&mut` parameter are not read either.

The tests are `crates/ripr/tests/returned_form_same_value_20956.rs`.

### An asserted operand that reads the owner's value through other code (#17872)

For a changed comparison, an equality whose operand holds the owner call
inside arithmetic or a method (`assert_eq!(size(100).max(5), 5)`) is
checked by folding the operand.

When the owner declares a primitive integer return, the call's arguments are
literals and the operand folds, the operand is evaluated at the owner's
baseline value and at its changed value. Equal results mean the assertion
passes on both versions, so it is not an exact observation of the change.
Different results, or anything that does not fold (a receiver, an unknown
function), keep the exact reading.

A boolean test of the value is one more folded method, not a rule of its own.
`assert_eq!(size(100).is_positive(), true)` is capped because both versions
answer `true`. An `is_*()` test the fold cannot evaluate keeps its reading:
`assert_eq!(pick(10).is_some(), true)` on an owner that moves from `None` to
`Some(10)` stays exact, since `is_some` is the bit that tells the versions
apart.

The rule only withholds the exact reading. The tests are
`crates/ripr/tests/collapsed_owner_operand.rs`.

### A `use super::*;` inside the test body (#20503)

`ripr agent stub` writes `use super::*;` inside the `#[test]` function. A
`use` in a block may bind any name, so the receiver walk used to stop there
and the finding said no test was seen calling the method. The body import is
now passed over, and the call is read as it is with the import at the top of
the test module, only when all of these hold:

- The import is exactly `use super::*;` with no attribute and no visibility,
  and a `let` in the same block binds the receiver. A `let` of that name
  under an attribute (`#[cfg(windows)]`) leaves the import unread.
- The test sits in an inline module, and the module's parent, in the same
  file, declares the owner type as a struct, enum or union under no `cfg`
  and holds the inherent `impl` of that bare type name that the changed
  method is in. A name the test calls (`make()`, `Set(0)`) is read in the
  value namespace: the parent must declare it as a function or a tuple
  struct, since a record struct leaves the call to a same-named constant.
- The test module has no other import or item that may bind the name, no
  macro call in item position and no `extern crate`.
- The body has no other import that may bind the name (an import the reader
  cannot split counts as one), no item of the name, and no macro call other
  than a std assertion, printing or formatting macro. A bare std macro name
  counts only when the file has no `macro_rules!` or rename of that name and
  no import of it other than an unaliased import of the same name from
  another crate; `std::` and `core::` paths count only when the file gives
  those names no other meaning.

Every other shape keeps the earlier reading. Known limits: a std macro name
that another file rebinds through `#[macro_use]` or through a module import
is not seen, and two `impl` blocks that share a source line are not told
apart. The receiver through a `Deref` wrapper does not read the body import.
The tests are `crates/ripr/tests/test_body_parent_glob_receiver.rs`.

### A bare `assert!` on a changed condition takes the context gate (#19988)

For a changed condition (a `predicate` probe), a bare `assert!` now takes
the same run-context gate as `assert_eq!`. Before, only `assert_eq!` was
gated for this family, so an `assert!(!over(10))` after
`if over(5) { return; }` kept a weak credit, and the finding asked for an
`assert_eq!`. Behind the same guard that `assert_eq!` was refused, so the
advice made the reading worse.

Now a guarded `assert!` is refused for the same reasons as `assert_eq!` (an
earlier conditional `return`, a call to a macro ripr cannot expand, a
closure that returns, a loop body). The finding reads
`reachable_unrevealed`, carries the "not credited" note, and names the
guard: move the check before the conditional return. An unguarded `assert!`
keeps its reading, and a guarded sibling test does not lower it.

An `assert!` inside an `if` branch or a `match` arm keeps the reading it had
before this gate, because the result that chose the branch is the test's own
check (`if let Ok(_) = g(2) { assert!(false, "..") }` fails when `g(2)`
starts to succeed). That holds when the test body has no `return`, `?`,
`break` or `continue` anywhere. It also holds (#20164) when every such exit
is one that cannot skip the branch: it is written after the assertion, or it
sits in a closure, `async` block or nested `fn` that does not hold the
assertion. A closure's own `return` or `?` then no longer refuses the test
for this assertion; every other test-wide refusal still applies.

That second reading is narrow. Only `if` branches, `match` arms and plain
blocks may hold the assertion, so a loop, closure or `async` block around it
keeps the refusal (a later `break` in a loop can skip the next iteration).
An exit written before the assertion keeps it too, including one in the
condition, the scrutinee, a match guard, a `let ... else`, a sibling arm or
an earlier loop, and so does a process exit or a root statement that never
returns. After `if over(5) { return; }` a branch-held `assert!` is still
refused. A bare `assert!` whose macro name another file may rebind
(`#[macro_use] extern crate`) also keeps its earlier reading, because this
gate is about whether the assertion runs. A test
that also holds an unconditional `assert!(false);` fails on both versions,
so it reads as an always-failing statement (#19186) and is not credited.

This rule only withholds credit. Reading a guard ripr could decide on
literals (`if over(5)`, where both versions answer `false`) is not part of
it. The tests are `crates/ripr/tests/predicate_assert_run_context.rs`.

### Constant and static receivers (#20378)

`CROCKFORD.encode(4)` calls `Encoding::encode` when `CROCKFORD` is a `const`
or `static` whose written type is `Encoding`. ripr reads that type from the
item, the same way it reads a `let` with a written type, for both questions
it asks: does the test call the owner, and does the assertion compare the
owner's own result.

The item must be in the test's own file. The test may name it directly
(through `use super::*` or `use super::CROCKFORD`), by a `self::`, `super::`
or `crate::` path, or through `let e = CROCKFORD;`. The reading is refused,
and the finding stays as it was, when:

- the test binds the name itself, has its own `use` or glob, or calls a macro
  ripr does not know, since each can put another item behind the name;
- the module has the name twice, or has an item macro call that could define
  it, or the item carries an attribute such as `#[cfg]`;
- the written type is generic or a path, or the type's name means something
  else in the test module than in the item's module.

The receiver's fields are inputs, so an item can hide a change. With
`shift: 0`, `data + self.shift` and `data - self.shift` agree, and the test
passes on both. ripr evaluates the old and new owner with the item's value
and gives no credit when they agree. When it cannot read the value and the
changed owner reads `self`, it gives no credit either. The same holds when it
cannot evaluate the owner, as with `format!("{}", data + self.shift)`. A test
that contains `mut` is treated as an unread value, because the copy may be
changed first, and so is a local the test binds more than once.

The tests are `crates/ripr/tests/item_receiver_pin.rs`.

### An exit of an owner with text (#21380)

`return format!("{s}_{x}");` inside `if x > 100 { .. }` is noticed by
`assert_eq!(label(101, "ab"), "ab_101")` and not by a call that passes 100.
The closed integer reading (#14387) does not cover it, because the owner takes
a text and returns one. ripr runs such an owner itself: the old and the new
version, on the literal arguments of the pinned call. The pin is credited only
when both results are known, they differ, and the pinned value is one of them.
The call may be spelled with its path (`mycrate::label(101, "ab")`, #23479).

The owner must be a plain free function whose parameters are integers of one
type, `bool` or `&str`, and which returns an integer, `bool`, `&str` or
`String`. Its body is `if` statements and `return`s before a last expression.
A value is a literal, a parameter, integer arithmetic that stays inside the
type, a comparison, `&&`, `||`, `!`, `to_string()`, `to_owned()`,
`String::from(..)`, `String::new()`, or `format!` with `{}`, `{0}` or `{name}`.
The changed line is a whole `return`, or the last expression of the body or of
a branch that ends it, and it is the only line of the owner the diff changes.

There is no credit when:

- an argument is not a literal, or the pinned value is neither a literal nor a
  name for one, as described below;
- the call runs a `let`, a loop, a macro other than `format!`, a format
  specification such as `{x:>4}`, or any other form not listed above, in
  either version. Such a form in a branch the call does not take is not read;
- the owner's file gives `String`, `str`, `bool`, `format!` or an integer type
  another meaning, or calls a macro where items stand (outside a
  `#[cfg(test)]` module), since that macro may declare one of them;
- the file starts from `use super::*` and the file that mounts it does any of
  this, or `ripr` cannot tell which file that is;
- the workspace declares its own `to_string` or `to_owned`, or hands either
  name to such a macro;
- the call runs `to_string()` or `to_owned()` on anything but a `&str`
  parameter or a string literal, and the owner's file, or a file its root
  `use super::*` opens, imports from anywhere but the standard library, since a
  dependency's trait may answer first;
- any of these held before the diff: each changed file is read again in its old
  text. A changed Rust file whose old text ripr cannot rebuild, and a removed
  `macro_use` or `extern crate` line, count as such a case;
- ripr does not read the whole diff, for example because `--path` leaves a
  changed file out or the diff deletes one, since a definition may be gone there.

The same two runs answer for a last expression such as `!(x >= 100) && flag`,
where no other reading shows that the changed line reaches the caller. When
both versions give one value, for example because `flag` is `false`, the pin
stays uncredited (#21370 withholds the same case on the lines other readings
credit). Where this witness is the only one, no other reading of an assertion
stands in for the pin.

The pinned value may be a name (#23398): a local the test binds once with a
plain `let` to a literal, or the one constant of that name in scope, a number
also through a second such name. This holds here and for the closed reading of
#14387. A `mut` local, a name bound twice, a path (`limits::MAX`) and a computed
value are not followed. A constant is not followed either when a removed line of
the diff may have held its old value, because a function and a constant that
move together pass the test on both versions.

The refusal for a call that never lets the changed comparison decide (#19523)
also reads `(x >= 100) && flag` and `!(x >= 100) || flag` (#21403), in any
number of parentheses and with comments inside, and there it only takes back
credit: a finding that already reads as a gap stays one. As in the form without
parentheses, only a call that is a whole operand of the assertion, or a local
bound to it, with a literal `flag` settles it: `own(100, true) as u8` and
`own(100, on)` read `propagation_unknown`. A chain of three operands, `&`, and
a call or a compound group as the other operand are not read.

### A call that hands back the old value (#23280)

The atomic `fetch_*` methods and `swap`, `mem::replace`, and `replace` on an
`Option`, a `Cell` or a `RefCell` return the value from before the call. When the
returned expression of the function changed only in the argument of such a call,
or from one `fetch_*` method to another, its first result is the same on both
versions. A test that sees nothing but that result observes no change, and its
assertions are set aside. All of these must be read:

- the call is the function's last expression, alone or inside literals,
  operators, casts and a type's constructor, and its place is a field or a
  parameter;
- the old and the new argument hold only names, fields, literals, `Some(..)`,
  sums and products. With a sum or a product the test passes literals, and no
  result can overflow the smallest number type;
- the test consists of plain `let`s, standard assertions and expressions without
  a loop, a branch, a closure or a block, and calls the function once;
- after that call it names no earlier local or static, and calls nothing but
  constructors and methods on the result.

A workspace function of the method's name, and a `Drop` that does something,
leave the credit as it was.
