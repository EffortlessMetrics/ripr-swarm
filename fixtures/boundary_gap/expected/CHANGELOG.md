# Golden Output Changes

## Pending — corpus cache generation 1.244 for the history-sync join (#17103)

The joined public-import tree takes analyzer cache schema 1.244 over main's
1.243. The portable unchanged-attempt snapshots now carry generation 1.244.
Their content commitments, verify bindings and receipt hashes were recomputed.
The test evidence and unchanged movement are identical to the prior fixture.

## Pending — corpus cache generation 1.242 for the history-sync join (#16016)

The joined public-import tree takes analyzer cache schema 1.242. The portable
unchanged-attempt snapshots now carry generation 1.242. Their content
commitments, verify bindings and receipt hashes were recomputed. The test
evidence and unchanged movement are identical to the prior fixture.

## Pending — corpus cache generation 1.243 for the variant-arm repair start (#11111)

A test whose one owner call the shared arm reading reads as selecting an
enum-variant arm now starts a match-arm repair, which bumps the analyzer cache
schema to 1.243 (1.242 is claimed in flight by #17103). The portable
unchanged-attempt snapshots now carry generation 1.243. Their content
commitments, verify bindings and receipt hashes were recomputed. The test
evidence and unchanged movement are identical to the prior fixture.

## Pending — corpus cache generation 1.241 for seam-column arm reading (#16945)

A seam now takes only the match arm its column sits in, and the emptiness arm
reading skips `#[cfg(any())]` arms, which bumps the analyzer cache schema to
1.241. The portable unchanged-attempt snapshots now carry generation 1.241.
Their content commitments, verify bindings and receipt hashes were recomputed.
The test evidence and unchanged movement are identical to the prior fixture.

## Pending — corpus cache generation 1.240 for cast and record-field folds (#14840)

The both-versions fold now reads integer casts and record-parameter fields,
which bumps the analyzer cache schema to 1.240. The portable unchanged-attempt
snapshots now carry generation 1.240. Their content commitments, verify
bindings and receipt hashes were recomputed. The test evidence and unchanged
movement are identical to the prior fixture.

## Pending — check-helper match-arm activation (#16469)

Refresh the portable unchanged-attempt snapshots and dependent commitments for
cache generation 1.239. All three seams retain their prior grip and movement.

## Pending — corpus cache generation 1.238 for ignored-test arm credit (#16942)

An `#[ignore]`d test, or one a `cfg_attr` may ignore, no longer selects a
match arm, which bumps the analyzer cache schema to 1.238. The portable
unchanged-attempt snapshots now carry generation 1.238. Their content
commitments, verify bindings and receipt hashes were recomputed. The test
evidence and unchanged movement are identical to the prior fixture.

## Pending — corpus cache generation 1.237 for enclosing-arm activation (#15401)

A seam inside a match arm that no related test input is read as selecting
now reads activation unknown, which bumps the analyzer cache schema to 1.237.
The portable unchanged-attempt snapshots now carry generation 1.237. Their
content commitments, verify bindings and receipt hashes were recomputed.
The test evidence and unchanged movement are identical to the prior fixture.

## Pending — corpus cache generation 1.236 for guarded closed comparisons (#15807)

The portable unchanged-attempt snapshots now carry generation 1.236. Their
content commitments, verify bindings and receipt hashes were recomputed.
The test evidence and unchanged movement are identical to the prior fixture.

## Pending — corpus cache generation 1.233 for type-qualified import-path affinity (#16523)

Import-path affinity for an owner inside an impl now needs the test line that
spells `::<name>` to name the owner's type or trait, which bumps the analyzer
cache schema to 1.233 (1.232 is claimed in flight). Move the portable
unchanged-attempt snapshots to 1.233, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed
first-action routing remain the same. No other fixture output is
regenerated.

## Pending — corpus cache generation 1.231 for bare-name return tails (#13037)

A bare owner parameter or `let`-bound local returned as the changed tail now
reaches the return-value sink, and the matching owner-scoped name alone no
longer confirms observation, which bumps the analyzer cache schema to 1.231.
Move the portable unchanged-attempt snapshots to 1.231, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed first-action
routing remain the same. No other fixture output is regenerated.

## Pending — corpus cache generation 1.230 for qualified pins and peeled bool payloads (#16400)

A path-qualified pin such as `mycrate::fee(4)` is now read as unpinned, and a
bool payload peeled from `Some`, `Ok` or `Err` is now compared, which changes
classified output for those shapes and bumps the analyzer cache schema to
1.230. Move the portable unchanged-attempt snapshots to 1.230, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed
first-action routing remain the same. No other fixture output is
regenerated.

## Pending — corpus cache generation 1.229 for manifest-named crate roots in macro visibility (#10298)

Macro visibility now reads a target a manifest names with `path`
(`[[test]]`, `[[bin]]`, `[[bench]]`, `[[example]]`, `[lib]`) as a crate
root, so a test-table generator such a root imports with
`#[macro_use] mod common;` reaches its rows, which bumps the analyzer cache
schema to 1.229 (1.227 is claimed in flight). Move the portable
unchanged-attempt snapshots to 1.229, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed
first-action routing remain the same. No other fixture output is
regenerated.

## Pending — corpus cache generation 1.228 for whole-value repo field grip (#7894)

Repo field discrimination now reuses the bounded whole-value field pin beside
legacy token matching, which bumps the analyzer cache schema to 1.228. Move the
portable unchanged-attempt snapshots to 1.228, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed first-action
routing remain the same. No other fixture output is regenerated.

## Pending — corpus cache generation 1.226 for binary crate roots in macro visibility (#10298)

Macro visibility now reads a file directly in `src/bin/` as a binary crate
root, so a test-table generator that `src/bin/<name>.rs` imports with
`#[macro_use] mod common;` from `src/bin/common/mod.rs` reaches its rows,
which bumps the analyzer cache schema to 1.226. Move the portable
unchanged-attempt snapshots to 1.226, recompute
the `raw_json_placeholder_v1` artifact content commitment, then the
dependent verify commitments and receipt byte hashes. Weak grip, unchanged
movement, historical currentness, incomplete receipt status and
fail-closed first-action routing remain the same. No other fixture output
is regenerated.

## Pending — corpus cache generation 1.225 for the producer-owned reach limit (#5492)

Repo-seam reach stages now carry a producer-owned typed
`unresolved_reach_limit` through classified-seam cache round trips, which
bumps the analyzer cache schema to 1.225. Move the portable
unchanged-attempt snapshots to 1.225, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed
first-action routing remain the same. No other fixture output is
regenerated.

## Pending — corpus cache generation 1.224 for expect-test fallback receivers (#7878)

Expect-test fallback comparisons now require their macro receiver, which bumps
the analyzer cache schema to 1.224. Move the portable unchanged-attempt
snapshots to 1.224, recompute the `raw_json_placeholder_v1` artifact content
commitment, then the dependent verify commitments and receipt byte hashes. Weak
grip, unchanged movement, historical currentness, incomplete receipt status and
fail-closed first-action routing remain unchanged. No other fixture output is
regenerated.

## Pending — corpus cache generation 1.220 for unselected match arms (#15359)

A match arm whose selecting input no visible test passes now reads activation
unknown instead of strongly gripped, which bumps the analyzer cache schema to
1.220. Move the portable
unchanged-attempt snapshots to 1.220, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed first-action
routing remain unchanged. No other fixture output is regenerated.

## Pending — corpus cache generation 1.219 for verified calls outside the rebinding query (#16462)

The transparent-macro rebinding scan now reads a call of any transparent
name as that standard macro unless the file or any other indexed file
binds it (a parent module's `macro_rules!` reaches its out-of-line
children), so a verified `anyhow!(format!(..))` elsewhere no longer reads
as a `format` binding, which bumps the analyzer cache schema to 1.219. Move the portable
unchanged-attempt snapshots to 1.219, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed
first-action routing remain the same. No other fixture output is
regenerated.

## Pending — corpus cache generation 1.218 for receiver kinds read after generics (#16352)

An owner's receiver kind is now read from its parameter list after the
generics, and typed `self: Self`, `self: &Self` and `self: &mut Self`
receivers are read, which can move a relation from a direct owner call to a
name-only match and bumps the analyzer cache schema to 1.218. Move the
portable unchanged-attempt snapshots to 1.218, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed
first-action routing remain the same. No other fixture output is
regenerated.

## Pending — corpus cache generation 1.217 for rootless grouped imports and body-scoped macro names (#16388)

A rootless grouped drop-in import (`use {anyhow::anyhow, ..};`) is now
verified by its own root, and a body-scoped macro name joins the binding
scan only when the wrapper invokes it bare, which bumps the analyzer cache
schema to 1.217. Move the portable unchanged-attempt snapshots to 1.217,
recompute the `raw_json_placeholder_v1` artifact content commitment, then
the dependent verify commitments and receipt byte hashes. Weak grip,
unchanged movement, historical currentness, incomplete receipt status and
fail-closed first-action routing remain the same. No other fixture output
is regenerated.

## Pending — corpus cache generation 1.216 for source-bound provider failures (#10864)

A property test whose provider verification failed is now an opaque repository
limit with typed failure outcomes in the provider identity, which bumps the
analyzer cache schema to 1.216. Move the portable unchanged-attempt snapshots to
1.216, recompute the `raw_json_placeholder_v1` artifact content commitment, then
the dependent verify commitments and receipt byte hashes. Weak grip, unchanged
movement, historical currentness, incomplete receipt status and fail-closed
first-action routing remain unchanged. No other fixture output is regenerated.

## Pending — corpus cache generation 1.215 for item macros naming serde_json (#16388)

An item-position macro whose tokens name `serde_json` now refuses bare
`json!` forwarding credit, which bumps the analyzer cache schema to 1.215.
Move the portable unchanged-attempt snapshots to 1.215, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed
first-action routing remain the same. No other fixture output is
regenerated.

## Pending — corpus cache generation 1.214 for bare imported logging macros (#16420)

A helper wrapper that logs through a bare leveled macro imported from an
audited tracing or log release now forwards its helper result, which bumps
the analyzer cache schema to 1.214. Move the portable unchanged-attempt
snapshots to 1.214, recompute the `raw_json_placeholder_v1` artifact
content commitment, then the dependent verify commitments and receipt byte
hashes. Weak grip, unchanged movement, historical currentness, incomplete
receipt status and fail-closed first-action routing remain the same. No
other fixture output is regenerated.

## Pending — corpus cache generation 1.213 for type-parameter-shadowed helpers (#12891)

A helper whose every call to a name is qualified by its own type parameter no
longer credits the same-spelled module function, which bumps the analyzer cache
schema to 1.213. Move the portable unchanged-attempt snapshots to 1.213,
recompute the `raw_json_placeholder_v1` artifact content commitment, then the
dependent verify commitments and receipt byte hashes. Weak grip, unchanged
movement, historical currentness, incomplete receipt status and fail-closed
first-action routing remain unchanged. No other fixture output is regenerated.

## Pending — corpus cache generation 1.212 for block arms that read a parameter (#10357)

A comma-less match block arm in a helper wrapper that only reads the
wrapper's parameter no longer reads as rebinding it, which bumps the
analyzer cache schema to 1.212. Move the portable unchanged-attempt
snapshots to 1.212, recompute the `raw_json_placeholder_v1` artifact
content commitment, then the dependent verify commitments and receipt byte
hashes. Weak grip, unchanged movement, historical currentness, incomplete
receipt status and fail-closed first-action routing remain the same. No
other fixture output is regenerated.

## Pending — corpus cache generation 1.211 for imported anyhow! wrappers (#10357)

A helper wrapper that calls bare `anyhow!` imported by a verified, audited
`use anyhow::anyhow;` now forwards its helper result, which bumps the
analyzer cache schema to 1.211. Move the portable unchanged-attempt
snapshots to 1.211, recompute the `raw_json_placeholder_v1` artifact
content commitment, then the dependent verify commitments and receipt byte
hashes. Weak grip, unchanged movement, historical currentness, incomplete
receipt status and fail-closed first-action routing remain the same. No
other fixture output is regenerated.

## Pending — corpus cache generation 1.210 for imported json! wrappers (#10357)

A helper wrapper that calls bare `json!` imported by a verified, audited
`use serde_json::json;` now forwards its helper result, which bumps the
analyzer cache schema to 1.210. Move the portable unchanged-attempt
snapshots to 1.210, recompute the `raw_json_placeholder_v1` artifact
content commitment, then the dependent verify commitments and receipt byte
hashes. Weak grip, unchanged movement, historical currentness, incomplete
receipt status and fail-closed first-action routing remain the same. No
other fixture output is regenerated.

## Pending — corpus cache generation 1.209 for standard trait rivals (#16040)

A `&self` or `&mut self` trait impl method on the text receiver path is now
name-only when a standard trait's method of the name comes at an earlier
probing step, which bumps the analyzer cache schema to 1.209. Move the portable unchanged-attempt snapshots to 1.209,
recompute the `raw_json_placeholder_v1` artifact content commitment, then the
dependent verify commitments and receipt byte hashes. Weak grip, unchanged
movement, historical currentness, incomplete receipt status and fail-closed
first-action routing remain the same. No other fixture output is
regenerated.

## Pending — corpus cache generation 1.208 for audited value-macro wrappers (#10357)

A helper wrapper that builds a value through a path-qualified
`anyhow::anyhow!` or `serde_json::json!` of an audited release now forwards
its helper result, which bumps the analyzer cache schema to 1.208. Move the
portable unchanged-attempt snapshots to 1.208, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed
first-action routing remain the same. No other fixture output is regenerated.

## Pending — corpus cache generation 1.207 for constructed trait receivers (#15956, #15428)

A trait impl method on a receiver built by an indexed constructor now relates
by `direct_owner_call` unless another method of the name may take the call,
and an inherent by-value twin withholds the relation, which bumps the
analyzer cache schema to 1.207. Move the portable unchanged-attempt snapshots
to 1.207, recompute the `raw_json_placeholder_v1` artifact content commitment,
then the dependent verify commitments and receipt byte hashes. Weak grip,
unchanged movement, historical currentness, incomplete receipt status and
fail-closed first-action routing remain the same. No other fixture output is
regenerated.

## Pending — corpus cache generation 1.206 for audited logging wrappers (#10357)

A helper wrapper that logs through a path-qualified leveled macro of an
audited `tracing` or `log` release (`tracing::info!(..)`) now forwards its
helper result, which bumps the analyzer cache schema to 1.206. Move the
portable unchanged-attempt snapshots to 1.206, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed
first-action routing remain the same. No other fixture output is regenerated.

## Pending — corpus cache generation 1.205 for compared boolean locals (#16296)

A boolean local compared with `true` (`let ok = value > 0; assert_eq!(ok,
true);`) now reads as its initializer, which bumps the analyzer cache schema
to 1.205. Move the portable unchanged-attempt snapshots to 1.205, recompute
the `raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed
first-action routing remain the same. No other fixture output is regenerated.

## Pending — corpus cache generation 1.204 for test-local binders (#14552)

A test whose every mention of the owner's name is bound by a local of its
body (`let dt = |x| x + 1;`, a closure parameter, a nested `fn dt`) no longer
relates by `direct_owner_call`, which bumps the analyzer cache schema to
1.204. Move the portable unchanged-attempt snapshots to 1.204, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed first-action
routing remain the same. No other fixture output is regenerated.

## Pending — corpus cache generation 1.202 for compared pattern oracles (#16290)

`assert_eq!(matches!(value, PATTERN), true)` now reads only as strong as its
pattern, which bumps the analyzer cache schema to 1.202. Move the portable
unchanged-attempt snapshots to 1.202, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed
first-action routing remain the same. No other fixture output is regenerated.

## Pending — corpus cache generation 1.201 for file-module nested-block renames (#16277)

A test in its own module file (`src/tests.rs` with `use super::*;`) whose
renamed call sits inside `assert!` or `assert_eq!` now reads the enclosing
module files, which bumps the analyzer cache schema to 1.201. Move the
portable unchanged-attempt snapshots to 1.201, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed first-action
routing remain the same. No other fixture output is regenerated.

## Pending — corpus cache generation 1.200 for or-pattern oracles (#16286)

A `matches!` or `assert_matches!` or-pattern whose alternatives all pin a
value now reads weak instead of exact, which bumps the analyzer cache schema
to 1.200. Move the portable unchanged-attempt snapshots to 1.200, recompute
the `raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed
first-action routing remain the same. No other fixture output is regenerated.

## Pending — corpus cache generation 1.199 for include-reading helper wrappers (#10357)

A helper wrapper that reads `include_str!` or `include_bytes!` before calling
its helper now forwards the helper's result, which bumps the analyzer cache
schema to 1.199. Move the portable unchanged-attempt snapshots to 1.199,
recompute the `raw_json_placeholder_v1` artifact content commitment, then the
dependent verify commitments and receipt byte hashes. Weak grip, unchanged
movement, historical currentness, incomplete receipt status and fail-closed
first-action routing remain the same. No other fixture output is regenerated.

## Pending — corpus cache generation 1.198 for discarded owner calls (#16258)

An owner call outside an untrusted inner macro whose statement discards the
result (`let _ = pick(0);`, `pick(0);`) no longer counts as a free
observation beside a macro-held call of the owner, which bumps the analyzer
cache schema to 1.198. Move the portable unchanged-attempt snapshots to 1.198,
recompute the `raw_json_placeholder_v1` artifact content commitment, then the
dependent verify commitments and receipt byte hashes. Weak grip, unchanged
movement, historical currentness, incomplete receipt status and fail-closed
first-action routing remain the same. No other fixture output is regenerated.

## Pending — corpus cache generation 1.197 for chained owner-result locals (#16219)

A local bound to an unwrapped or chained owner call whose only uses sit inside
an inner macro the analyzer does not trust (`let r = pick(0).unwrap();
assert_eq!(check_ok!(r), ..)`) now makes that assertion read as an unknown
oracle for the owner, which bumps the analyzer cache schema to 1.197, above
the 1.196 that #14116 already took on main. Move the
portable unchanged-attempt snapshots to 1.197, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed first-action
routing remain unchanged. No other fixture output is regenerated.

## Pending — corpus cache generation 1.196 for propagated fallible check helpers (#14116)

A test-local check helper with a `?` now lends its assertion when every eager
call in the test is `check(..)?`, which bumps the analyzer cache schema to
1.196. Move the portable unchanged-attempt snapshots
to 1.196, recompute the `raw_json_placeholder_v1` artifact content commitment,
then the dependent verify commitments and receipt byte hashes. Weak grip,
unchanged movement, historical currentness, incomplete receipt status and
fail-closed first-action routing remain unchanged. No other fixture output is
regenerated.

## Pending — corpus cache generation 1.195 for macro-held owner-result locals (#16192)

A plain local bound to an owner call whose only uses sit inside an inner
macro the analyzer does not trust (`let r = pick(0); assert_eq!(check_ok!(r),
..)`) now makes that assertion read as an unknown oracle for the owner, which
bumps the analyzer cache schema to 1.195. Move the
portable unchanged-attempt snapshots to 1.195, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed first-action
routing remain unchanged. No other fixture output is regenerated.

## Pending — corpus cache generation 1.194 for non-empty array loops (#14116)

An assertion inside a `for` loop over any non-empty array now counts as run,
not only one over a constant-row table, which bumps the analyzer cache schema
to 1.194. Move the portable unchanged-attempt snapshots to 1.194, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed first-action
routing remain unchanged. No other fixture output is regenerated.

## Pending — corpus cache generation 1.193 for macro-held owner calls (#16188)

An assertion whose every call of the owner sits inside an inner macro the
analyzer does not trust (a name outside the evaluating standard macros, or one
the test file defines with `macro_rules!`) now reads as an unknown oracle for
that owner, which bumps the analyzer cache schema to 1.193. Move the portable
unchanged-attempt snapshots to 1.193, recompute the `raw_json_placeholder_v1`
artifact content commitment, then the dependent verify commitments and receipt
byte hashes. Weak grip, unchanged movement, historical currentness, incomplete
receipt status and fail-closed first-action routing remain unchanged. No other
fixture output is regenerated.

## Pending — corpus cache generation 1.192 for manifest-rebound assertion roots (#10150)

A `std::` or `core::` assertion whose root the test's own manifest binds to a
Cargo package (`std = { package = .. }`) now reads as an unknown oracle, which
bumps the analyzer cache schema to 1.192 (1.190 is left for #13041). Move the
portable unchanged-attempt snapshots to 1.192, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent
verify commitments and receipt byte hashes. Weak grip, unchanged movement,
historical currentness, incomplete receipt status and fail-closed first-action
routing remain unchanged. No other fixture output is regenerated.

## Pending — corpus cache generation 1.191 for env!-reading helper wrappers (#10357)

A helper wrapper that reads `env!` or `option_env!` before calling its helper
now forwards the helper's result, which bumps the analyzer cache schema to
1.191 (1.190 is left for #13041). Move the portable unchanged-attempt snapshots
to 1.191, recompute the `raw_json_placeholder_v1` artifact content commitment,
then the dependent verify commitments and receipt byte hashes. Weak grip,
unchanged movement, historical currentness, incomplete receipt status and
fail-closed first-action routing remain unchanged. No other fixture output is
regenerated.

## Pending — corpus cache generation 1.189 for std-rooted imports beside generated tests (#12876)

A macro-generated test beside an import of std's own item under an exempt
macro name (`use std::panic;`) keeps its invocation scopes, which bumps the
analyzer cache schema to 1.189 (1.188 is left for #13041). Move the portable
unchanged-attempt snapshots to 1.189, recompute the `raw_json_placeholder_v1`
artifact content commitment, then the dependent verify commitments and receipt
byte hashes. Weak grip, unchanged movement, historical currentness, incomplete
receipt status and fail-closed first-action routing remain unchanged. No other
fixture output is regenerated.

## Pending — corpus cache generation 1.187 for attribute-macro generated tests (#12857)

A macro-generated test that carries an unrecognised attribute macro takes no
invocation scopes, which bumps the analyzer cache schema to 1.187. Move the
portable unchanged-attempt snapshots to 1.187, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent verify
commitments and receipt byte hashes. Weak grip, unchanged movement, historical
currentness, incomplete receipt status and fail-closed first-action routing
remain unchanged. No other fixture output is regenerated.

## Pending — explicit Cargo harness path identity (#15846)

Classified cache generation 1.185 binds a harness flag to the selected Cargo
target. The portable unchanged-attempt pair and its verification and receipt
commitments were refreshed. The pair retains its original seam classifications.

## Pending — corpus cache generation 1.184 for rebound std macro scopes (#12852)

A macro-generated test that sits beside a rebound std macro name takes no
invocation scopes, which bumps the analyzer cache schema to 1.184. Move the
portable unchanged-attempt snapshots to 1.184, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent verify
commitments and receipt byte hashes. Weak grip, unchanged movement, historical
currentness, incomplete receipt status and fail-closed first-action routing
remain unchanged. No other fixture output is regenerated.

## Pending — corpus cache generation 1.182 after module-const reach (#13592)

A module-level `const` read only by a same-module function gains a reader
entry, which bumps the analyzer cache schema to 1.182. Move the portable
unchanged-attempt snapshots to 1.182, recompute the `raw_json_placeholder_v1`
artifact content commitment, then the dependent verify commitments and receipt
byte hashes. Weak grip, unchanged movement, historical currentness, incomplete
receipt status and fail-closed first-action routing remain unchanged. No other
fixture output is regenerated.

## Pending - branch-local return-value grip (#14496)

A `return_value` seam inside a branch the pinned call does not take no longer
keeps strong grip. In the portable unchanged-attempt snapshots the two tail
`if`/`else` branch values now credit only the call that reaches them: the
non-reaching oracle reads `weak` and sorts after the reaching one, so
`related_tests`, `nearest_test_to_imitate`, `related_test` and the `reach`
summary move for `src/lib.rs:3` and `src/lib.rs:5`. Refresh the artifact content
commitment, then the dependent verify commitments and receipt byte hashes. The
predicate seam, its weak grip, unchanged movement, historical currentness,
incomplete receipt status and fail-closed first-action routing remain unchanged.
No other fixture output is regenerated.

## Pending - tail `if`/`else` branch-value seams (#14385)

The portable unchanged-attempt snapshots now list the owner's two tail
`if`/`else` branch values (`src/lib.rs:3` and `src/lib.rs:5`) as strongly
gripped, non-headline `return_value` seams beside the predicate seam. Refresh the
snapshot metrics and artifact content commitment, the verify artifact's
unchanged seams and commitments, and the receipt byte hashes. The predicate seam,
its weak grip, unchanged movement, historical currentness, incomplete receipt
status and fail-closed first-action routing remain unchanged. No other fixture
output is regenerated. The snapshots carry cache generation 1.181 from
main (#12801).

## Pending — corpus cache generation 1.181 after #12757 (#12801)

Success-only assertions no longer discriminate a failure seam, which bumps the
analyzer cache schema to 1.181. Move the portable unchanged-attempt snapshots
to 1.181, recompute the `raw_json_placeholder_v1` artifact content commitment,
then the dependent verify commitments and receipt byte hashes. Weak grip,
unchanged movement, historical currentness, incomplete receipt status and
fail-closed first-action routing remain unchanged. No other fixture output is
regenerated.

## Pending — corpus cache generation 1.180 after #14326

A constructed field spelled with a logical-or no longer reads as an opaque
closure, which bumps the analyzer cache schema to 1.180. Move the portable
unchanged-attempt snapshots to 1.180, recompute the `raw_json_placeholder_v1`
artifact content commitment, then the dependent verify commitments and receipt
byte hashes. Weak grip, unchanged movement, historical currentness, incomplete
receipt status and fail-closed first-action routing remain unchanged. No other
fixture output is regenerated.

## Pending — corpus cache generation 1.177 after #13432 (#13956)

#13432 bumped the analyzer cache schema to 1.177 but left the portable
unchanged-attempt snapshots at 1.175. Move the corpus generation to 1.177,
recompute the `raw_json_placeholder_v1` artifact content commitment, then the
dependent verify commitments and receipt byte hashes. Weak grip, unchanged
movement, historical currentness, incomplete receipt status and fail-closed
first-action routing remain unchanged. No other fixture output is regenerated.

## Pending — cross-surface annotation conformance (#12925)

Add the existing finding projection as `sarif.json` and `github.txt` under
RIPR-SPEC-0008 cross-surface conformance. Class, canonical identity,
configured severity and refusal guidance come from the existing producer;
the check/human goldens and analyzer behavior are unchanged.

## Pending — proposed repair-target projection (#3162)

PR-guidance working-set cards now emit `suggested_test.proposed_target`
(`null` when the producer has no governed proposal). Re-hashed
`pr-guidance/exact-line/comments.json` into the gate-decision subject
`content_hash` fields that consume that file. Repair-target kind remains
`related_test` on these fixtures.

## Pending — foreign embedded type cache generation (#10684)

The portable unchanged-attempt snapshots follow corpus cache generation 1.121
to 1.122 for the embedded-type identity reading in pushed-element equality.
Refresh the corpus generation and artifact content commitment, then the
dependent verify commitments and receipt byte hashes. Weak grip, unchanged
movement, historical currentness, incomplete receipt status and fail-closed
first-action routing remain unchanged. No other fixture output is regenerated.

## Pending — Display placeholder-edit refusal cache generation (#9836)

The portable unchanged-attempt snapshots follow corpus cache generation 1.120
to 1.121 for the Display `write!` placeholder-edit refusal. Refresh the corpus
generation and artifact content commitment, then the dependent verify
commitments and receipt byte hashes. Weak grip, unchanged movement, historical
currentness, incomplete receipt status and fail-closed first-action routing
remain unchanged. No other fixture output is regenerated.

## Pending — literal fold and sole-glob reach cache generation (#10479)

The portable unchanged-attempt snapshots follow corpus cache generation 1.119
to 1.120 for the literal-only integer fold and the sole-glob owner reach.
Refresh the corpus generation and artifact content commitment, then the
dependent verify commitments and receipt byte hashes. Weak grip, unchanged
movement, historical currentness, incomplete receipt status and fail-closed
first-action routing remain unchanged. No other fixture output is regenerated.

## Pending — integration composition to cache generation 1.119 (#8610, #10792)

Integration update:
The `#8610` entry below was generated at the candidate's own `1.114`
generation. Merging `main` composed that semantic transition onto main's
classified line (`1.114` #9478, `1.115` #10797, `1.116` #10819, `1.117`
#10839, `1.118` #10814), so the admitted generation for this candidate is
`1.119` (sharded/compact `0.126`). The two `unchanged-after-attempt`
snapshots adopt `"cache_schema_version": "1.119"` with their content commitments
recomputed through the same raw-JSON placeholder procedure, and
`agent-verify.json` / `agent-receipt.json` adopt the derived commitments
and artifact byte hashes. No boundary-gap evidence, movement class or
envelope field changed; only the corpus generation and the commitments
that cover it moved. The snapshots still carry producer facts frozen at
the original run; a head-qualified regeneration remains hosted-proof
work for the qualification lane.

## Pending — direct boolean boundary grip (#8610)

Reason:
RIPR-SPEC-0197 advances the classified corpus cache from 1.113 to 1.114 for
direct boolean boundary owner grip. Refresh the live portable
`first-useful-action/unchanged-after-attempt/{before,after}.repo-exposure.json`
goldens and their dependent `agent-verify.json` and `agent-receipt.json`
commitments. The boundary-gap fixture still has one weakly gripped seam;
its evidence, corpus content hash and unchanged movement are preserved.

Generation:
The frozen native producer at `874bc60ae9fb78c101de7bc54a07dbfa6b07fd6c`
(binary SHA-256 `3bf8329d41f624b0a017a9867a21bd2cc87b56f0f3ad2127a7131867ffb9cdae`)
ran `ripr check --root fixtures/boundary_gap/input --format repo-exposure-json`.
Applied the existing `normalize_unchanged_repo_exposure_producer_fixture`
normalization and raw-JSON placeholder commitment, then ran native
`ripr agent verify` and `ripr agent receipt` on the normalized artifact chain.
The snapshots differ only in corpus generation and content commitment; verify
differs only in the two snapshot commitments. The portable receipt retains
its established envelope and adopts only the three native-produced artifact
byte hashes. Its eight literal envelope differences from this native receipt
remain explicit fixture data; full envelope equivalence is not claimed.

Validation:
Native check, verify, receipt and first-action commands exited 0. Verify remains
`historical_noncurrent`, weak-to-weak and unchanged with an empty evidence delta;
the receipt remains incomplete with a missing analysis outcome. First-action
JSON and Markdown match their existing goldens after the existing cwd/time
normalization and retain `missing_required_artifact`. Removing the evidence
record, changing its gap state or replacing its commitment each exited 2 at
the mutated after artifact's content-commitment check. These are results from
the named frozen producer; the current-head CLI-smoke test was not executed
during this bounded regeneration.

## Pending — suffixed integer activation cache generation (#10839)

The portable unchanged-attempt snapshots follow corpus cache generation 1.116
to 1.117 for whole suffixed decimal arguments in repository activation. The
native CLI-smoke failure on merge `f36d916b3579e8bfcddd7bee5305787fb8b749ac`
records the normalized production snapshot: it differs from the prior fixture
only at the corpus generation and artifact content commitment. Refresh those
two fields and their dependent verify commitments and receipt byte hashes.
Weak grip, unchanged movement, historical currentness, incomplete receipt
status and fail-closed first-action routing remain unchanged. No other fixture
output is regenerated.

## Pending — typed function-pointer composition (#9478, #9705)

The bounded typed function-pointer owner proof composes with accepted shared-target
assertion contexts and effect-assertion admission. The classified corpus cache
advances from 1.97 to 1.98; full, sharded/compact and file-fact generations retain
their distinct invalidation roles. The accepted compiled-language identity suffix
is preserved.

The clean native producer at `28f9a5fcf6fb8901afb2513067ce78bd70b7ba7a` generated
`ripr check --format repo-exposure-json` for `fixtures/boundary_gap/input`; the
existing CLI-smoke normalization was applied. Native `agent verify` and
`agent receipt` then verified the dependent commitments. Only the corpus version
and dependent content/file hashes changed. The portable receipt envelope is
retained with three native-verified input hashes; its five literal differences
from the native envelope are not claimed equivalent. Historical noncurrentness,
incomplete status, weak grip and fail-closed first-action routing are unchanged.

Updated: `first-useful-action/unchanged-after-attempt/{before,after}.repo-exposure.json`,
`agent-verify.json` and `agent-receipt.json`.

## Prior candidate — boundary_gap (9478)

Reason:
RIPR-SPEC-0197 (#9478) advances the classified Rust corpus cache to 1.95
for bounded typed function-pointer owner pins, preserving accepted fixture-receiver,
recording-double and Display
pin transition at 1.93. Regenerated the portable
unchanged-attempt snapshots from the native producer using the existing CLI
test's normalization, then regenerated verify and refreshed the existing portable
receipt's file commitments against native receipt output. Its portable envelope
is retained. Only the cache identifier and dependent content/file commitments change. Historical
currentness, incomplete receipt status, unchanged weak grip and fail-closed
first-action routing are preserved.

Updated:
- `first-useful-action/unchanged-after-attempt/{before,after}.repo-exposure.json`
- `first-useful-action/unchanged-after-attempt/agent-verify.json`
- `first-useful-action/unchanged-after-attempt/agent-receipt.json`

### test_case arrow row classified-cache generation parity

The same snapshots follow corpus cache generation 1.112 to 1.113 for a clean
`#[test_case(.. => literal)]` row read as the harness-compared return
(RIPR-SPEC-0231 rule 9, #9619), with the same scope: generation, content
commitment, dependent verify commitments and receipt byte hashes only.

### call-in-term accumulator classified-cache generation parity

The same snapshots follow corpus cache generation 1.113 to 1.114 for an
accumulator update that adds a same-file function's value, read as a
`return_value` change (RIPR-SPEC-0360, #9478), with the same scope: generation,
content commitment, dependent verify commitments and receipt byte hashes only.

### test_case arrow row input substitution cache generation parity

The same snapshots follow corpus cache generation 1.114 to 1.115 for the arrow row
read with its inputs substituted into the returned expression (RIPR-SPEC-0231
rule 9, #10797), with the same scope: generation, content commitment, dependent
verify commitments and receipt byte hashes only.

### rebound let literal classified-cache generation parity

The same snapshots follow corpus cache generation 1.115 to 1.116 for a `let`
literal that a tuple, struct or `for` pattern rebinds no longer pairing with the
owner call (RIPR-SPEC-0158, #10819), with the same scope: generation, content
commitment, dependent verify commitments and receipt byte hashes only.

### Drop scope-end carrier cache generation parity

The same snapshots follow corpus cache generation 1.117 to 1.118 for a standard
`Drop::drop` credited through a scope-end carrier (RIPR-SPEC-0240, #10814), with
the same scope: generation, content commitment, dependent verify commitments and
receipt byte hashes only.

## Pending — boundary_gap (9)

Reason:
RIPR-SPEC-0153 (#3213) advances the classified Rust corpus generation to 1.81
when directly test-gated helpers become evidence-only. Keep the portable
unchanged-attempt snapshots and their dependent content/file commitments in
sync. Under RIPR-SPEC-0020 the scenario still has unchanged weak grip, an
incomplete receipt, and the same fail-closed first-action route; no finding,
movement, status, limit, or tamper assertion changes.

Validation:
The existing `first_useful_action_corpus_pins_routing_cases` CLI test passes
with default features and with `--no-default-features --features lang-rust`.
It compares snapshots with the production normalizer and verifies the receipt
hash chain. Only the corpus version and its transitive commitments changed;
no blanket fixture regeneration was used.

Updated:
- `first-useful-action/unchanged-after-attempt/{before,after}.repo-exposure.json`
- `first-useful-action/unchanged-after-attempt/agent-verify.json`
- `first-useful-action/unchanged-after-attempt/agent-receipt.json`

## Pending — boundary_gap (8)

Reason:
PR review round 1: the gate `subject` block now covers every CLI-supplied
decision-changing input (baseline, labels files, calibration, receipts,
policy ledgers), not only the candidate sources, and carries `labels_sha256`
for `--labels` strings; the pr-guidance and gap-ledger hashes are computed
from the same bytes their readers parsed. Decisions, status, summary counts,
and Markdown are unchanged; only the additive `subject` inputs grew.
`analyzer_version` stays pinned as in (6).

Command:
`RIPR_UPDATE_FIXTURES=1 cargo test -p ripr --lib -- calibrated_gate_fixture_matrix_matches_checked_outputs baseline_fallback_disclosure_fixture_matrix_matches_checked_outputs` re-generated the matrix goldens; the six `gate-adoption` scenarios were re-generated by the just-built `ripr gate evaluate` with the exact `dogfood_gate_adoption_args` argument sets (exit codes 0,0,0,3,3,2), pinned and adopted by hand.

Updated:
- `expected/calibrated-gate/*/gate-decision.json` (7 scenarios)
- `expected/gate-adoption/*/gate-decision.{json,md}` (6 scenarios)

# Golden Output Changes

## Pending — boundary_gap (7)

Reason:
#5263: gate-decision.json now records a `subject` identity block — the writing
binary's `analyzer_version` plus, per consumed input document, a sha256
content hash of the exact bytes consumed, and (for pr-guidance documents
carrying a `run_receipt`) the producer's resolved base/head SHAs, root
identity, and cache identity copied verbatim. A stale gate receipt (older
binary, changed guidance document at the same path) is no longer
byte-indistinguishable from a fresh one. Decisions, status, summary counts,
and Markdown are unchanged; the JSON gains only the additive `subject` block.
`analyzer_version` is pinned to a fixed placeholder in goldens because it
stamps the local build; the renderer's own stamp is shape-checked before the
pin is applied.

Command:
`RIPR_UPDATE_FIXTURES=1 cargo test -p ripr --lib -- calibrated_gate_fixture_matrix_matches_checked_outputs baseline_fallback_disclosure_fixture_matrix_matches_checked_outputs` re-generated the matrix goldens; the six `gate-adoption` scenarios were re-generated by the just-built `ripr gate evaluate` with the exact arguments in `xtask/src/dogfood.rs::dogfood_gate_adoption_args` (exit codes 0,0,0,3,3,2 as each scenario expects), then pinned and adopted by hand.

Updated:
- `expected/calibrated-gate/*/gate-decision.json` (7 scenarios)
- `expected/gate-adoption/*/gate-decision.{json,md}` (6 scenarios)

# Golden Output Changes

## Pending — boundary_gap (6)

Reason:
#4307 residual: the front panel's guidance-route top issue
(`top_issue_from_guidance`) still synthesized a per-surface `ripr agent verify`
line without the persisted redirect, so the summary-only case did not write the
`agent-verify.json` artifact a receipt reads. It now reuses the shared
`agent_verify_command` builder (ADR-0019), matching the review-card surface the
landed RIPR-SPEC-0068 batch already covers for repair-start inputs.
Classification, placement, actionability, receipt and gate decisions are
unchanged.

Command:
The `summary-only/pr-review-front-panel.{json,md}` pins were hand-edited to the
builder's exact root-anchored redirect (`<cwd>/` placeholder per the #3872
rule); the corpus test projects the renderer cwd before comparing and before
re-blessing, so `RIPR_UPDATE_FIXTURES=1 cargo test -p ripr --lib
output::pr_review_front_panel::tests::pr_review_front_panel_matches_fixture_corpus
-- --exact` reproduces the Markdown pin and asserts the JSON pin unchanged.

Updated:
- `expected/pr-review-front-panel/summary-only/pr-review-front-panel.json`
- `expected/pr-review-front-panel/summary-only/pr-review-front-panel.md`

## Pending — boundary_gap (5)

Reason:
RIPR-SPEC-0068, #4307: actionable review cards persist the verify and analysis-outcome files read by their receipt command. The outcome command preserves the producing review's selected base, including repositories without main/master defaults. Gate routes and downstream first-action/front-panel output carry the same commands. Classification, placement, actionability and gate decisions are unchanged.

Command:
`RIPR_UPDATE_FIXTURES=1 cargo test -p ripr --lib output::review_comments::tests::review_comments_pr_guidance_fixtures_pin_required_cases -- --exact --nocapture` and the corresponding exact `output::gate::tests::calibrated_gate_fixture_matrix_matches_checked_outputs` test generated their checked outputs. The just-built CLI generated repair-start JSON with `first-action --root . --pr-guidance fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json` and front-panel JSON/Markdown with `pr-review front-panel --root fixtures/boundary_gap/input --pr-guidance fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json --first-action fixtures/boundary_gap/expected/first-useful-action/repair-start/first-useful-action.json`; only `generated_at` was pinned to the existing fixture timestamp. The exact first-action fixture test generated its Markdown with the same explicit opt-in. Affected module tests then checked these outputs without opt-in.

Gate-adoption outputs were generated by the just-built `ripr gate evaluate` with the exact six scenario arguments in `xtask/src/dogfood.rs::dogfood_gate_adoption_args`: the same exact-line guidance, each existing mode and its labels/baseline/recommendation-calibration inputs, with outputs under `target/ripr/dogfood/gate-adoption/<scenario>`. The checker has no update opt-in. After reviewing the generated files, only the outcome command and persisted verify redirect were adopted; status/count/exit and all other JSON/Markdown fields were checked unchanged. Missing-baseline config-error outputs stayed byte-identical. `cargo test -p xtask tests::dogfood_blocking_gate_report_is_self_contained -- --exact` reproduced the omitted adoption-golden failure before this update and checks it afterward.

Updated:
- `expected/pr-guidance/{capped,changed-test-skip,exact-line,owner-function-line,same-file-line,summary-only}/comments.{json,md}`
- `expected/calibrated-gate/{acknowledged-waiver,baseline-check-existing,calibrated-high-confidence-new-gap,calibration-disagreement,visible-only-advisory}/gate-decision.{json,md}`
- `expected/gate-adoption/{acknowledged,baseline-aware,baseline-new-gap,calibrated-gate,visible-only}/gate-decision.{json,md}`
- `expected/first-useful-action/repair-start/first-useful-action.{json,md}`
- `expected/pr-review-front-panel/repair-start/pr-review-front-panel.{json,md}`

## Pending — boundary_gap (4)

Reason:
RIPR-SPEC-0020 / RIPR-SPEC-0023, #3999/#4000 merged with #4304: the first-action commands #4304 added (`commands.analysis_outcome`, the persisted `agent verify` redirect) and the `agent status` handoff now carry the bound `--root <cwd>/fixtures/boundary_gap/input` like every other first-action command, so the analyzed subject and the redirect anchor name the same repository. The front panel echoes those commands. The typed verify/receipt `command_specs` keep the portable `--root .` with `cwd` at the repository root.

Command:
`cargo xtask dogfood` produced outputs under `target/ripr/dogfood/{first-useful-action,pr-review-front-panel}/*`, with the renderer cwd projected to `<cwd>` and `generated_at` pinned exactly as the dogfood comparison does; then `cargo xtask dogfood` re-run clean

Updated:
- `expected/first-useful-action/{actionable,stale,unchanged-after-attempt}/first-useful-action.{json,md}`
- `expected/pr-review-front-panel/{actionable,blocked}/pr-review-front-panel.{json,md}`

## Pending

Reason:
#4304: the actionable first-action route now persists `agent verify` to the `--verify-json` path the receipt command reads and adds `commands.analysis_outcome`, which writes the `analysis-outcome.json` a complete receipt needs. The front panel carries the new command as `top_issue.analysis_outcome_command`.

Command:
`cargo xtask dogfood` produced outputs under `target/ripr/dogfood/{first-useful-action,pr-review-front-panel}/*`, with the renderer cwd projected to `<cwd>` and `generated_at` kept; then `cargo test -p ripr --lib -- first_useful_action pr_review_front_panel`

Updated:
- `expected/first-useful-action/actionable/first-useful-action.{json,md}`
- `expected/pr-review-front-panel/{actionable,blocked}/pr-review-front-panel.{json,md}`

## Pending

Reason:
#3906 (F60-14, F60-2(c)): gate-decision Markdown leads a carried repair start with the after-phase step and labels verify and receipt as the manual alternative that names its prerequisites; the front panel and first-useful-action manual labels name the same prerequisites. JSON is unchanged.

Command:
`RIPR_UPDATE_FIXTURES=1 cargo test -p ripr --lib -- first_useful_action_matches_repair_start_fixture pr_review_front_panel_matches_fixture_corpus calibrated_gate_fixture_matrix_matches_checked_outputs baseline_fallback_disclosure_fixture_matrix_matches_checked_outputs`; gate adoption Markdown from `cargo xtask dogfood` actual outputs

Updated:
- `expected/calibrated-gate/*/gate-decision.md`
- `expected/gate-adoption/*/gate-decision.md`
- `expected/first-useful-action/repair-start/first-useful-action.md`
- `expected/pr-review-front-panel/repair-start/pr-review-front-panel.md`

## Pending

Reason:
RIPR-SPEC-0067: refresh CLI-backed gate adoption receipts and pin a self-contained blocking repair route

Command:
`cargo test -p xtask tests::dogfood_blocking_gate_report_is_self_contained -- --exact --test-threads=1`

Updated:
- `expected/gate-adoption/{visible-only,acknowledged,baseline-aware,baseline-new-gap,calibrated-gate}/gate-decision.json`
- `expected/gate-adoption/{visible-only,acknowledged,baseline-aware,baseline-new-gap,calibrated-gate}/gate-decision.md`
- `expected/gate-adoption/README.md`

## Pending

Reason:
RIPR-SPEC-0067: project producer-owned gate repair routes into the human and generated-CI summary surface

Command:
`cargo test -p ripr output::gate --lib -- --test-threads=1`

Updated:
- `expected/calibrated-gate/*/gate-decision.md`
- `expected/calibrated-gate/README.md`

## Pending

Reason:
RIPR-SPEC-0025: pin and exercise PR inline comment publish-plan cases against the read-only producer

Command:
`cargo test -p ripr inline_comment_publish_plan`

Updated:
- `expected/pr-inline-comment-publisher/README.md`
- `expected/pr-inline-comment-publisher/corpus.json`
- `expected/pr-inline-comment-publisher/*/comments.json`
- `expected/pr-inline-comment-publisher/*/existing-comments.json`
- `expected/pr-inline-comment-publisher/*/comment-publish-plan.json`
- `expected/pr-inline-comment-publisher/*/comment-publish-plan.md`

## Pending

Reason:
RIPR-SPEC-0024: pin report-packet index packet navigation cases before the producer changes

Command:
`cargo xtask check-fixture-contracts`

Updated:
- `expected/report-packet-index/README.md`
- `expected/report-packet-index/corpus.json`
- `expected/report-packet-index/*/index.json`
- `expected/report-packet-index/*/index.md`

## Pending

Reason:
RIPR-SPEC-0023: update PR review front-panel cases for the read-only producer

Command:
`cargo test -p ripr pr_review_front_panel`

Updated:
- `expected/pr-review-front-panel/README.md`
- `expected/pr-review-front-panel/corpus.json`
- `expected/pr-review-front-panel/*/pr-review-front-panel.json`
- `expected/pr-review-front-panel/*/pr-review-front-panel.md`

## Pending

Reason:
RIPR-SPEC-0020: pin first-useful-action routing cases before the report producer exists

Command:
`cargo test -p ripr first_useful_action`

Updated:
- `expected/first-useful-action/README.md`
- `expected/first-useful-action/corpus.json`
- `expected/first-useful-action/*/first-useful-action.json`
- `expected/first-useful-action/*/first-useful-action.md`

## Pending

Reason:
RIPR-SPEC-0019: pin canonical test-oracle assistant loop replay corpus across recommendation, handoff, receipt, and PR ledger projection

Command:
`cargo test -p ripr test_oracle_assistant`

Updated:
- `expected/test-oracle-assistant-loop/canonical/README.md`
- `expected/test-oracle-assistant-loop/canonical/pr-guidance.json`
- `expected/test-oracle-assistant-loop/canonical/pr-evidence-ledger.json`
- `expected/test-oracle-assistant-loop/canonical/test-oracle-assistant-proof.json`
- `expected/test-oracle-assistant-loop/canonical/test-oracle-assistant-proof.md`

## Pending

Reason:
RIPR-SPEC-0001: baseline current predicate boundary fixture output

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0005: pin editor-facing seam diagnostic and code-action expectations for the boundary-gap fixture

Command:
`cargo test -p ripr boundary_gap_lsp`

Updated:
- `expected/lsp-diagnostics.json`
- `expected/lsp-code-actions.json`

## Pending

Reason:
RIPR-SPEC-0001: unknown findings must include stop reasons

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
Human output formatting: align Discriminate spacing with other RIPR evidence lines.

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0001: oracle-strength-v2 distinguishes exact, broad, and smoke oracles

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0001: local delta flow names the returned value sink for changed predicates

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0001: activation modeling names observed values and missing equality discriminator

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0001: evidence-first output renders flow, activation, weakness, and next action

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0026 output(language): RustAdapter tags each Finding with language=rust; check.json gains the additive optional language field

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
audit LSP code-action titles: seam->test gap, analysis->Refresh Analysis

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/lsp-code-actions.json`

## Pending

Reason:
schema 0.2: dedup assertion text into finding-level assertion_texts map (#1035)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
content-addressed-probe-ids-#1053

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
platform-stable content-addressed ids (#1053): normalize owner path separators in fp8

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
spec-0068: add gap_state+receipt_command to all working-set cards; tokenize summary_reason vocabulary

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
SPEC-0068: add gap_state+receipt_command to working-set cards; tokenize summary_reason vocabulary; add reject-list tests

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
add run_status field to agent-seam-packets-json output per RIPR-SPEC-0091 pilot artifact bound

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
additive: add related_tests_total cap field (mirrors repo-exposure pattern)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
add relation_reason and relation_confidence fields to related_test JSON output

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
bound default human output to start-here triage; human-full preserves exhaustive evidence

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
add human-full golden for exhaustive evidence-promotion projection while default human stays bounded

Command:
cargo xtask goldens check

Updated:
- `expected/human-full.txt`

## Pending

Reason:
changed semantic heads use canonical parser expressions and content-addressed probe identities

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending

Reason:
#2103: additive changed_files_by_language field and changed_rust_files now Rust-only count

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending

Reason:
#2567: default human render no longer prints a 'Hidden: 0 lower-priority finding(s) omitted' block when nothing was omitted; the format pointers now sit under a 'More:' heading. Formatting-only drift; no evidence, class, or JSON change.

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending

Reason:
Issue #2598: default human output now exposes bounded explain and context follow-up commands for the selected finding.

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending

Reason:
Issue #2659: finding navigation commands now preserve the analyzed root, diff or artifact scope and shell-safe identity.

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending

Reason:
RIPR-SPEC-0147: publish typed analysis outcome in human and JSON output.

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending

Reason:
RIPR-SPEC-0147: align fixture outputs with the typed incomplete-outcome and unquoted human outcome contract.

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending

Reason:
RIPR-SPEC-0023: classification hint added to digest (#2614)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending

Reason:
RIPR-SPEC-0122: render the missing-discriminator value without restating the label

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending

Reason:
RIPR-SPEC-0151: rebless check JSON for the additive source_currentness field; classifications, stages, confidence, counts, and recorded coordinates remain unchanged.

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`

## Pending

Reason:
RIPR-SPEC-0160: the additive git_candidate_subject identity field (null for ordinary runs) in the check JSON identity block

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (2)

Reason:
RIPR-SPEC-0084: CheckInput default base is now None (was origin/main); --diff fixture envelopes honestly omit the inapplicable top-level base and record base_revision null. Only base/base_revision changed; findings, counts, and input_identity byte-identical.

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (3)

Reason:
#3906: the boundary seam passes the repair-packet flip (RIPR-SPEC-0087 §8), so its LSP code actions gain the repair start (`Start repair: copy repair command`, `ripr.copyAgentRepairCommand`) ahead of the agent-loop actions; every other action is unchanged.

Command:
`cargo test -p ripr --lib lsp::tests::boundary_gap_lsp_code_actions_match_fixture_expectation`

Updated:
- `expected/lsp-code-actions.json`

## Pending — boundary_gap (5)

Reason:
RIPR-SPEC-0122: human-full carries per-finding drill-in commands (#4379); digest why-line names the incomplete stage; unreached static_unknown asks for a test first

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (6)

Reason:
RIPR-SPEC-0122: discriminator evidence line no longer says yes on findings that are not exposed

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (7)

Reason:
RIPR-SPEC-0122: bounded human check output leads the exposure line with the plain word the summary uses (weak, no path, unknown) before the schema value

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
Agent brief before-snapshot command creates target/ripr/workflow before redirecting into it (#4592)

Command:
Edited by hand; the brief golden is compared by `editor_agent_loop_fixture_outputs_match_expected` in `crates/ripr/tests/cli_smoke.rs`.

Updated:
- `expected/editor-agent-loop/agent-brief.json`

## Pending — boundary_gap (8)

Reason:
RIPR-SPEC-0122: the analysis outcome and state lines lead with plain words; the id stays in parentheses

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (9)

Reason:
#4324 / RIPR-SPEC-0122: the bounded digest names all five stage states on one compact Evidence line (reach, infection, propagation, observation, discriminator) instead of letting the positional 2-line detail window hide the decisive stages behind a bare count; the detail window keeps its two lines and the remainder line now reads `N more detail line(s) in --format human-full`. JSON output is unchanged.

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/human.txt`

## Pending — boundary_gap (10)

Reason:
RIPR-SPEC-0122: #4321 additive per-finding id lines in human-full (drill-in identifiers)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (9)

Reason:
RIPR-SPEC-0122: #4321 additive per-finding id lines in human-full (drill-in identifiers)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (11)

Reason:
RIPR-SPEC-0122: #4322 summary header names all seven classes with canonical tokens and a shown/total denominator

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (12)

Reason:
RIPR-SPEC-0122: check names the one-step ripr agent stub route for Rust value gaps (#5355)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (13)

Reason:
RIPR-SPEC-0224: related tests ripr examined stay listed and each names why it misses the change (#5344); verdicts unchanged

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (14)

Reason:
RIPR-SPEC-0224: a matched related test keeps its oracle kind and strength in full output and adds why it still misses; verdicts unchanged

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (15)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted. The three inherited config_identity drifts in wrapper_seam_callee_call_attribution reproduce on the base and are not part of this blessing.

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (16)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted.
RIPR-SPEC-0045: the Rust producer now populates Finding.canonical_gap and canonical_gap_id (#5268) with the gap:rust identity shape; additive output members only - golden-drift.json shows zero semantic flips (no added/removed findings, no class/oracle/stop-reason changes) across all 388 drifted surfaces

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (17)

Reason:
RIPR-SPEC-0002: merge of origin/main (#5268 canonical_gap for Rust and sibling updates) onto the #5996 workspace-relative location owner — expected files regenerate through the merged tree

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (18)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (19)

Reason:
RIPR-SPEC-0122: a predicate's before is cut to the same span as its after (#6995)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (20)

Reason:
RIPR-SPEC-0122 #5471: stub route printed only when the resolver yields a stub, with --kind; refusal or nothing otherwise (merge re-bless)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — #4478 corpus-currentness cache generation

Reason: RIPR-SPEC-0197 advances classified cache generation 1.62 to 1.63.
After integrating the passive Rust-corpus subject producer, the unchanged
first-action snapshots still pinned 1.62. The real producer's normalized
snapshot differs only in this generation and its content commitment; seam
classification, corpus content hash, evidence and unchanged movement are
preserved. Refresh the before/after producer snapshots and their verify/receipt
commitments without promoting the deliberately incomplete portable receipt.

Commands: `ripr check --root fixtures/boundary_gap/input --format repo-exposure-json`,
then the corpus's canonical `ripr agent verify` and `ripr agent receipt` commands.
Apply the existing portable root/head/worktree normalization from
`normalize_unchanged_repo_exposure_producer_fixture`, and recompute the existing
raw-JSON placeholder commitment. The receipt retains its established portable
projection; only dependent artifact hashes are refreshed.

## Pending — boundary_gap (21)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (22)

Reason:
RIPR-SPEC-0001: bounded human check drill-down prints the eligible seam repair line (ripr repair <seam-id>, #8166 Slice C); fixture seam is the repair-eligible weakly gripped boundary gap

Command:
`cargo xtask goldens bless --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (23)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (24)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

### #8479 — classified-cache generation parity

The unchanged-after-attempt before/after corpus generation moves from 1.81 to
1.82 for the metadata-only field-selector limitation (RIPR-SPEC-0229). Content
commitments and dependent verify/receipt byte hashes follow that exact change.
Routing, unchanged movement, incomplete receipt and all tamper controls remain.
The live producer normalization test validates this bounded fixture update.

### #5500 / #5502 — direct-record selector cache generation

The unchanged-after-attempt portable snapshots follow the internal semantic
cache generation from 1.82 to 1.83. Their content commitments, native verify
commitments and receipt byte hashes bind that exact metadata change. Semantic
evidence, historical/noncurrent status, weak/unchanged movement and incomplete
receipt routing remain unchanged; the producer-equality and tamper tests remain
strict. The receipt is an existing portable negative-control input, not a new
receipt-presentation golden.

### #8592 — classified-cache generation parity

The unchanged-after-attempt before/after corpus generation moves from 1.83 to
1.84 for check-helper argument pins (RIPR-SPEC-0197). Content commitments and
dependent verify/receipt byte hashes follow that exact change. Routing,
unchanged movement, incomplete receipt and all tamper controls remain.

### #8600 — classified-cache generation parity

The unchanged-after-attempt before/after corpus generation moves from 1.84 to
1.85 for the call-fact budget withholding on repo seams. Content commitments
and dependent verify/receipt byte hashes follow that exact change. Routing,
unchanged movement, incomplete receipt and all tamper controls remain.

### #8948 — classified-cache generation parity

The unchanged-after-attempt before/after corpus generation moves from 1.85 to
1.86 for the cached observed-value test file. Content commitments and
dependent verify/receipt byte hashes follow that exact change. Routing,
unchanged movement, incomplete receipt and all tamper controls remain.

### #4680 / #9146 - module-motion classified-cache generation parity

The unchanged-after-attempt portable snapshots follow corpus cache generation
1.86 to 1.87. The actual normalized producer value was retained by the Rust-only
CI run39597733101 on8d00251e when the strict producer-equality test exposed this
stale pin. Recovery reproduced the prior fixture byte-for-byte, then verified
that only the generation and its content commitment changed. The dependent
verify commitments and receipt byte hashes bind those exact updated bytes.
Semantic evidence, historical/noncurrent status, advisory output, unchanged
movement, incomplete receipt routing and all tamper controls remain unchanged.
This is a portable negative-control input update, not a new execution receipt.

### #8051 - debug-assertion profile limit classified-cache generation parity

The unchanged-after-attempt portable snapshots follow corpus cache generation
1.87 to 1.88 for the `debug_assert_eq!` profile limit. Only the generation and
its content commitment changed; the dependent verify commitments and receipt
byte hashes bind those exact updated bytes. Semantic evidence, unchanged
movement, incomplete receipt routing and all tamper controls remain unchanged.
This is a portable negative-control input update, not a new execution receipt.

### #8606 - mock call-count side-flip classified-cache generation parity

The unchanged-after-attempt portable snapshots follow corpus cache generation
1.88 to 1.89 for mock call-count side flips (RIPR-SPEC-0305). Only the
generation and its content commitment changed; the dependent verify
commitments and receipt byte hashes bind those exact updated bytes. Semantic
evidence, unchanged movement, incomplete receipt routing and all tamper
controls remain unchanged. This is a portable negative-control input update,
not a new execution receipt.

### tokio spawned-task assertion pins classified-cache generation parity

The unchanged-after-attempt portable snapshots follow corpus cache generation
1.89 to 1.90 for joined `tokio::spawn` assertion pins (RIPR-SPEC-0197). Only
the generation and its content commitment changed; the dependent verify
commitments and receipt byte hashes bind those exact updated bytes. Semantic
evidence, unchanged movement, incomplete receipt routing and all tamper
controls remain unchanged. This is a portable negative-control input update,
not a new execution receipt.

### skip-guarded table rows classified-cache generation parity

The unchanged-after-attempt portable snapshots follow corpus cache generation
1.90 to 1.91 for table loops that open with a literal skip-list guard
(RIPR-SPEC-0229). Only the generation and its content commitment changed; the
dependent verify commitments and receipt byte hashes bind those exact updated
bytes. Semantic evidence, unchanged movement, incomplete receipt routing and
all tamper controls remain unchanged. This is a portable negative-control
input update, not a new execution receipt.

### caller-loop selector limit classified-cache generation parity

The unchanged-after-attempt portable snapshots follow corpus cache generation
1.91 to 1.92 for the caller-loop selector limit (RIPR-SPEC-0240, #5503). Only
the generation and its content commitment changed; the dependent verify
commitments and receipt byte hashes bind those exact updated bytes. Semantic
evidence, unchanged movement, incomplete receipt routing and all tamper
controls remain unchanged. This is a portable negative-control input update,
not a new execution receipt.

### fixture-receiver and recording-double limits classified-cache generation parity

The unchanged-after-attempt portable snapshots follow corpus cache generation
1.93 to 1.94 for the fixture-receiver and recording-double limits
(RIPR-SPEC-0240, #9609, #9610). Only the generation and its content commitment
changed; the dependent verify commitments and receipt byte hashes bind those
exact updated bytes. Semantic evidence, unchanged movement, incomplete receipt
routing and all tamper controls remain unchanged. This is a portable
negative-control input update, not a new execution receipt.

### same-file assertion-wrapper limit classified-cache generation parity

The same snapshots follow corpus cache generation 1.94 to 1.95 for the
same-file assertion-wrapper limit (RIPR-SPEC-0120, #7089), with the same
scope: generation, content commitment, dependent verify commitments and
receipt byte hashes only.

### pinned-shape limit classified-cache generation parity

The same snapshots follow corpus cache generation 1.95 to 1.96 for the
pinned-shape limit (RIPR-SPEC-0240, #9440), with the same scope: generation,
content commitment, dependent verify commitments and receipt byte hashes only.

### Prior-candidate typed function-pointer pins (1.96)

The unchanged-after-attempt snapshots follow cache generation 1.95 to 1.96
for typed pointer owner pins (RIPR-SPEC-0197, #9478). A clean native producer
at 39d5d7ad728055b090965cc1d60bb9006813c78a supplied the snapshot, verify and
receipt outputs. The existing CLI-test normalization changes only generation,
content commitments and dependent byte hashes. Historical currentness and the
incomplete portable receipt remain explicit. Five literal envelope differences
from the native receipt are retained, including an absent portable
`seam.guidance_note` versus native `null`; four differences remain if absent and
null are treated as equal. Full envelope equivalence is not claimed.

### Prior-candidate typed function-pointer pins classified-cache generation parity (1.97)

The snapshots follow cache generation 1.96 to 1.97 for typed pointer owner
pins (RIPR-SPEC-0197, #9478), preserving the accepted pinned-shape generation
1.96. A clean native producer at
b084e86a1ccbfdbaebf23fb250043eb675ecde3b supplied the snapshot, verify and
receipt outputs. Existing CLI-test normalization changes only the generation,
content commitments and dependent byte hashes. Historical currentness and the
incomplete portable receipt remain explicit. Five literal envelope differences
from the native receipt are retained, including an absent portable
`seam.guidance_note` versus native `null`. Full envelope equivalence is not
claimed.

### effect-assertion execution admission classified-cache generation parity

The same snapshots follow corpus cache generation 1.96 to 1.97 for effect-family
assertion execution admission (RIPR-SPEC-0197, #8927), with the same scope:
generation, content commitment, dependent verify commitments and receipt byte
hashes only.

### macro_rules! test tables classified-cache generation parity

The same snapshots follow corpus cache generation 1.100 to 1.101 for same-file
`macro_rules!` test tables that index one generated test per row
(RIPR-SPEC-0117, #6925), with the same scope: generation, content commitment,
dependent verify commitments and receipt byte hashes only.

### Cross-file macro_rules! test tables classified-cache generation parity

The same snapshots follow corpus cache generation 1.102 to 1.103 for
`macro_rules!` test tables whose generator is defined in another file
(RIPR-SPEC-0117 example 9, #6925), with the same scope: generation, content
commitment, dependent verify commitments and receipt byte hashes only.

### Exported macro_rules! test tables classified-cache generation parity

The same snapshots follow corpus cache generation 1.104 to 1.105 for
`#[macro_export]` test generators named by `use crate::name;`
(RIPR-SPEC-0117, #10298), with the same scope: generation, content
commitment, dependent verify commitments and receipt byte hashes only.

### Exported macro_rules! crate-path calls classified-cache generation parity

The same snapshots follow corpus cache generation 1.106 to 1.107 for
top-level `crate::name!` calls to `#[macro_export]` test generators
(RIPR-SPEC-0117, #10298), with the same scope: generation, content
commitment, dependent verify commitments and receipt byte hashes only.

### `#[test_case]` literal rows classified-cache generation parity

The same snapshots follow corpus cache generation 1.107 to 1.108 for
literal-row `#[test_case]` bodies (RIPR-SPEC-0120, #10190), with the same
scope: generation, content commitment, dependent verify commitments and
receipt byte hashes only.

## Pending — boundary_gap (25)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (26)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (27)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — boundary_gap (28)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

### one-line else-if ladder classified-cache generation parity

The same snapshots follow corpus cache generation 1.98 to 1.99 for the
one-line `else if` ladder tail (#9630), with the same scope: generation,
content commitment, dependent verify commitments and receipt byte hashes only.

### equal-valued arm sink limit classified-cache generation parity

The same snapshots follow corpus cache generation 1.99 to 1.100 for the
equal-valued arm sink limit (#9843), with the same scope: generation,
content commitment, dependent verify commitments and receipt byte hashes only.

### multi-line equal-valued arm sink limit classified-cache generation parity

The same snapshots follow corpus cache generation 1.101 to 1.102 for the
rustfmt-layout equal-valued arm sink limit (#10134), with the same scope:
generation, content commitment, dependent verify commitments and receipt byte
hashes only.

### loop accumulator classified-cache generation parity

The same snapshots follow corpus cache generation 1.103 to 1.104 for the
returned loop-accumulator update (#6485), with the same scope: generation,
content commitment, dependent verify commitments and receipt byte hashes only.

### table-driven loop-accumulator classified-cache generation parity

The same snapshots follow corpus cache generation 1.105 to 1.106 for the
table-driven loop-accumulator pin (#6485), with the same scope: generation,
content commitment, dependent verify commitments and receipt byte hashes only.

### indirect owner call limit classified-cache generation parity

The same snapshots follow corpus cache generation 1.108 to 1.109 for owners
reached without a placeable call and the `cfg_attr` test reading
(RIPR-SPEC-0240, #9442, #9443), with the same scope: generation, content
commitment, dependent verify commitments and receipt byte hashes only.

### Exported macro_rules! grouped-import classified-cache generation parity

The same snapshots follow corpus cache generation 1.109 to 1.110 for
grouped `use crate::{a, b};` imports of `#[macro_export]` test generators
(RIPR-SPEC-0117, #10298), with the same scope: generation, content
commitment, dependent verify commitments and receipt byte hashes only.

### polling helper owner pin classified-cache generation parity

The same snapshots follow corpus cache generation 1.110 to 1.111 for an
`async` owner called through a test-local polling helper (RIPR-SPEC-0197,
#9478), with the same scope: generation, content commitment, dependent verify
commitments and receipt byte hashes only.

### Arrow-separated macro_rules! table rows classified-cache generation parity

The same snapshots follow corpus cache generation 1.111 to 1.112 for
`name => (..)` rows of a local `macro_rules!` test table (RIPR-SPEC-0117,
#10298), with the same scope: generation, content commitment, dependent
verify commitments and receipt byte hashes only.

## Pending — boundary_gap (29)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (30)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (31)

Reason:
RIPR-SPEC-0122: #10920 review - the weak-infection hint claimed no test input tells the versions apart; the admitted relational sibling case (#10916) has asserted inputs that evaluate differently, so the hint now states the assertion-level fact

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (32)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (33)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (34)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (35)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (36)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — boundary_gap (37)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — corpus cache generation 1.178 after #12641 (#5346)

The per-byte slice-counter boundary credit bumps the analyzer cache schema to
1.178. Move the portable unchanged-attempt snapshots to 1.178, recompute the
`raw_json_placeholder_v1` artifact content commitment, then the dependent verify
commitments and receipt byte hashes. Weak grip, unchanged movement, historical
currentness, incomplete receipt status and fail-closed first-action routing
remain unchanged. No other fixture output is regenerated.

## Pending — boundary_gap (38)

Reason:
RIPR-SPEC-0122: the top-gap Safe next action points at the Next step the digest prints (#14173)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/human.txt`

## Pending — boundary_gap (39)

Reason:
RIPR-SPEC-0008: SARIF alert messages are one plain line (#15374)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/sarif.json`

## Pending — boundary_gap (40)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/human.txt`

## Pending — boundary_gap (41)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — boundary_gap (42)

Reason:
RIPR-SPEC-0318: the fixture input root sits below the checkout's Git top-level, where the repair attempt refuses, so check names the top-level instead of printing a start (#16428, #16498)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/human.txt`

## Pending — boundary_gap (43)

Reason:
RIPR-SPEC-0001: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/human.txt`

## Pending — boundary_gap (44)

Reason:
RIPR-SPEC-0108: cache generation 1.222/0.224 joins history-sync import with receiver-kind reading after generics (#16016)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/human.txt`

## Pending — boundary_gap (45)

Reason:
RIPR-SPEC-0108: cache generation 1.222/0.224 joins history-sync import with receiver-kind reading after generics (#16016)

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/human.txt`

## Pending — boundary_gap (46)

Reason:
RIPR-SPEC-0186 #16016: the history-preserving public import amended this
fixture's expected LSP diagnostic to record the narrower pairing authority's
weaker reading of the discriminate stage. The restored same-test pairing
authority reads the owner's boundary call as paired, so the diagnostic's
discriminate stage reads `yes` again. The expected output is restored to the
value production renders; no other field changes.

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/lsp-diagnostics.json`

## Pending — boundary_gap (47)

Reason:
RIPR-SPEC-0068 #16016: the public import carried this fixture's PR-guidance
expectation from a tree whose evidence serialization predates the domain
types' move into `ripr-contract`, so its pinned `evidence_digest` and
`projection_sha256` no longer matched the projection the imported code
renders. Re-pinning moves those two derived digests only; every projected
field (class, severity, file, line, related test, summary) and every rendered
comment is byte-identical to the previous expectation.

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/pr-guidance/capped/comments.json`
- `expected/pr-guidance/changed-test-skip/comments.json`
- `expected/pr-guidance/exact-line/comments.json`
- `expected/pr-guidance/owner-function-line/comments.json`
- `expected/pr-guidance/same-file-line/comments.json`
- `expected/pr-guidance/summary-only/comments.json`

## Pending — boundary_gap (48)

Reason:
RIPR-SPEC-0068 #16016: the PR-guidance expectation's re-pinned evidence
digest moved the content hash the gate decision records for that input. The
five calibrated-gate expectations re-pin that hash; every gate decision,
count and status is unchanged.

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/calibrated-gate/acknowledged-waiver/gate-decision.json`
- `expected/calibrated-gate/baseline-check-existing/gate-decision.json`
- `expected/calibrated-gate/calibrated-high-confidence-new-gap/gate-decision.json`
- `expected/calibrated-gate/calibration-disagreement/gate-decision.json`
- `expected/calibrated-gate/visible-only-advisory/gate-decision.json`

## Pending — boundary_gap (49)

Reason:
RIPR-SPEC-0068 #16016: the gate adoption expectations record a content hash
of the PR-guidance input, and the re-pinned PR-guidance digest moved it. The
six expectations re-pin that hash; every gate decision, count and status is
unchanged, and the rendered Markdown is byte-identical.

Command:
`cargo xtask goldens bless boundary_gap --reason "..."`

Updated:
- `expected/gate-adoption/acknowledged/gate-decision.json`
- `expected/gate-adoption/baseline-aware/gate-decision.json`
- `expected/gate-adoption/baseline-new-gap/gate-decision.json`
- `expected/gate-adoption/calibrated-gate/gate-decision.json`
- `expected/gate-adoption/missing-baseline-config/gate-decision.json`
- `expected/gate-adoption/visible-only/gate-decision.json`
