# RIPR-SPEC-0005: Repo Seam Inventory and Test Grip

Status: proposed

## Problem

`ripr` currently produces `Finding` and `StageEvidence` from diff-scoped
analysis. This works for Voice A (changed-line probe shapes), but it does not
inventory the full set of behavior seams in a repository or classify how
strongly current tests grip each seam.

Campaign 4B needs a first-class seam model so that:

1. The analyzer can walk production files and enumerate seams independent of a
diff.
2. Each seam carries stable, deterministic identifiers that do not depend on
file walk order.
3. Test-grip evidence can attach to seams, not just to changed-line findings.
4. Editor diagnostics and agent packets can surface ungripped seams without
requiring a diff input.
5. Badge counts can derive from seam classification without breaking the
existing schema.

Without a spec-locked seam model, `RepoSeam` boundaries would be implicit and
the mapping from seam classification to existing `ExposureClass` and badge
counts would be accidental.

## Behavior

Actual Rust match arms carry parser-owned geometry from the pattern start
through the complete arm body and optional trailing comma (#5905). The
`=>` token remains the identity and internal display anchor; the `match`
keyword shape remains span-less. Macro token-tree arrows and unavailable
parser geometry never receive fabricated spans. Repo-seams schema 0.3 and
repo-exposure schema 0.5 emit `line` as the span start line when a span is
available, so multiline patterns have coherent coordinates. Span-less
entries retain their display line. Existing source-line change ranking and
unique-innermost/ambiguous finding ownership remain separate consumers.

`ripr` should be able to inventory a repository and emit a seam catalog where
each seam carries:

- **SeamId**: a stable, deterministic identifier.
- **SeamKind**: the category of behavior seam (e.g. `predicate_boundary`,
`error_variant`, `return_value`, `field_construction`, `side_effect`,
`match_arm`, `validation_branch`, `call_presence`).
- **RequiredDiscriminator**: what a test would need to observe to grip this
seam (e.g. exact boundary value, exact error variant, exact return value).
- **TestGripEvidence**: reach / activate / propagate / observe / discriminate
facts built from existing test/oracle analysis.
- **SeamGripClass**: the classification derived from the evidence (e.g.
`strongly_gripped`, `weakly_gripped`, `ungripped`, `reachable_unrevealed`,
`activation_unknown`, `propagation_unknown`, `observation_unknown`,
`discrimination_unknown`, `opaque`, `intentional`, `suppressed`).

A `call_presence` seam asks whether tests notice that a call is gone. It is
emitted only for a call whose value is discarded: a call statement, `let _ =`,
`_ =` or a `_`-prefixed binding, a closure or async block body, the tail of a
unit function, or `return f()` in a unit function. A same-module
`type X = ();` alias used as a bare return path is unit too (#7101).
Qualified paths (`other::Unit`, `Self::Output`), a further alias of that
name, a function or impl/trait type parameter of the same name (including
`r#Unit` vs `Unit`), associated types, nested functions, `#[cfg]` aliases
(including trivia between `cfg` and `(` and a raw `r#cfg` path), a
`cfg_attr` that introduces `cfg`, an unknown or proc-macro-like attribute
on the alias, the function, or an enclosing impl/trait/module (including one
introduced through `cfg_attr`), a competing same-name `use`,
and aliases shadowed in a `const` or `static` block stay unresolved and
read as a value. A same-named const generic, `#[cfg_attr(_, allow(..))]`,
`#[doc]`, `#[expect(..)]`, `#[inline]`, and a one-prefix raw-ident spelling of a unit
alias or return path do not refuse the alias.
A call whose value feeds a consumer (a condition or scrutinee, a named binding,
an operand, an argument, a receiver, a field or index base, an element, a
`for` iterable, or a non-unit return through block tails, `if` branches and
match arms) emits no `call_presence` seam: deleting it does not compile, so no
mutant asks that question, and the consumer's predicate, return or error seam
carries the behavior (#6677). Diff-scope `call_deletion` probes are unchanged,
except that a bare local accumulator update (`count += f(x);`) is not one
(RIPR-SPEC-0228, Problem).

The seam inventory should be deterministic: two runs over the same source tree
with the same analyzer version and configuration must produce the same seam IDs
in the same order.

When competing methods need receiver identity, a compact impl type name does
not establish the module of a qualified initializer or type annotation
(#8782). `foreign::Type { .. }`, `foreign::Type(..)`,
`foreign::Type::new(..)` and `let x: foreign::Type = ..` remain unresolved
in that matcher. Rust lexical whitespace, including non-ASCII line separators
and direction marks, and raw identifiers cannot erase the qualifier.
Bare type heads and enum variants retain their existing bounded handling;
an independent supported local call can still establish the relation.
One exception is bounded to the owner's own crate (#14036): in an integration
test that is a test-crate root of the root package, `krate::Type::ctor(..)`
reads as the owner's type only when `krate` is the root package's library
identifier, the changed owner is a method of a top-level `impl` of a library file (a
function-local or inline-module namesake type is not), a constructor of that type is indexed,
exactly one type of that name is indexed in the workspace (#14083: with `mod a; mod b; pub use b::Rng;`
the path names `b::Rng`, so a changed `a::Rng` method gets no direct call; two same-named types
fail closed to a name-only relation even when the path is the owner's), and
neither the file nor the test body declares, imports, renames or globs `krate`.
A foreign crate, a shadowing module, a renamed crate and a test module child
keep the refusal above.
An annotation of exactly two segments is read by the same rule as a
crate-qualified constructor of RIPR-SPEC-0197 (#22588): `let x: krate::Type`,
`&krate::Type` and `krate::Type<..>` type the local when `krate` is a workspace
library's name, its root shows the workspace's one declaration of `Type` to
everyone, and nothing in the test's body or module may give `krate` to
something nearer. The initializer is not read, since the annotation states the
type. `crate::`, `self::` and `super::` annotations and longer paths keep the
refusal.
A bare tuple-constructor head (`Wrap(4).doubled()`) is not the owner's type
when the owner's `impl` is not a root item of the test's file and that file
declares its own root `struct`, `enum` or `union` of the name (#18930): a
root item shadows any glob import, so the head is the file's type and the
test never runs the owner. A file that also names the type in a non-glob
`use` keeps the existing reading, since such an import can only sit in a
nested module. The rule only withholds the direct relation.
Bare generic annotations retain function-pointer, associated-type and
const-expression arguments; punctuation inside those arguments cannot truncate
the type or hide a qualified trailing path.
Owner-aware direct call paths keep their existing authority. Only the
conventional constructors `Type::new(..)`, `Type::default()` and
`Type::from(..)` read as that type; `new_*`, `from_*` and `with_*` spellings
are a naming convention, not a return type, and stay unresolved (#8782). This
rule adds no general type resolution, factory-return inference, unique-name
receiver proof or borrowed-helper context expansion.

When the analyzed root is the repository root, repo automation and fixture data
are outside the product seam surface. The walker excludes `xtask/` and the
top-level `fixtures/` tree so repo-scoped public signals describe the published
`ripr` package, not its harness. Passing a fixture workspace itself as `--root`
still analyzes that fixture normally.

Generated Rust that `ripr check` skips is also outside the seam surface.
Inventory reuses `GeneratedRustSources::for_repo`: conventional generated names
and directories, additive `[languages.rust] generated_file_patterns`, generator
headers and `cargo vendor` markers. Exact normalized `handwritten_files` paths
exempt naming conventions only; explicit patterns, headers and vendor markers
retain precedence. Default exclusions remain unchanged.

Skipped files do not emit seams or supply test-grip evidence. The corpus
fingerprint covers the analyzed set, so toggling inclusion and editing included
source invalidate the cache, while edits confined to excluded bytes do not.
On Unix, the stat shortcut also binds each file's device and inode. Replacing
a containing directory cannot reuse old facts merely because replacement files
have the same paths, sizes and timestamps. Old cache entries remain intact.
Repo-exposure discloses `generated_rust_source_skipped` without changing
`run_status` to a truncated scan. Both generated patterns and handwritten-file
inclusions are consumed config for its artifact input identity, including when
diff adapter selection excludes Rust: the inventory producer remains Rust-only.
A before/after pair with different inclusion policy is not comparable.

Classified cache reuse binds the effective typed producer-consumed configuration
through the same canonical identity as repo-exposure artifacts. Changing an oracle
strength while retaining identical raw configuration text, including absent text,
invalidates full classified and count facts. Content-read, fingerprint-rebuilt and
current-input export keys agree on that identity. Raw configuration text remains
an additional conservative invalidator; parser file facts remain oracle-policy-independent.

### Bounded Inherent Helper Reach

A helper-name graph proposes a route; it does not establish an inherent
method's receiver identity. High helper credit requires a bounded executable
same-file chain whose last hop passes the direct owner's receiver, module/type
shadow and assertion-binding refusals. An inherent wrapper entry also requires
its own receiver identity. Declaration spellings, including split-line function
headers, do not supply self edges; genuine same-name local-receiver delegation
remains supported. Verified unit-struct bindings retain their existing helper
reach through the shared unit-struct authority.

Only evaluated operands of unambiguously bound supported assertions supply
receiver evidence. Module or imported macro shadows refuse that interpretation
in both diff and repository consumers; a sibling module's private macro does
not shadow a real assertion outside it. Foreign or unresolved helper last hops
cannot make the private owner strongly gripped. General type resolution,
parameter/field flow and cross-file helper receiver inference remain outside
this bounded admission. The retained corpus accuracy losses keep their
runtime truth and false-actionable accounting.

### Bounded Rust module motion

Moving a free function from its parent module to an ordinary inline child or
file-backed child must preserve the semantic evidence of an accessible direct
observer (#4680). A same-named sibling must not become that owner. An explicit
import with an incompatible asserted return value must retain the existing
semantic contradiction. This contract does not make location-bearing seam or
symbol IDs invariant: their file, owner path and coordinates deliberately change.
A source snapshot identity changes with source motion, but identical source trees
under different absolute roots must produce the same portable identity.

A current indexed observer in a manifest-certified default `src/lib.rs` or
`src/main.rs` remains `InlineUnit` when its owner moves to another file. Discovery
uses the observer's target kind: `autobins = false` does not disable a default
library, and `autolib = false` does not disable a default binary. A disabled
corresponding target, malformed discovery flag, moved/custom target or arbitrary
`src/*.rs` file does not gain this default-root authority. Existing cross-file
fallback classification remains unchanged outside the certified roots. Repair
target selection and rendered repair cards consume that indexed target identity.

Ordinary private-child visibility can disprove a direct observer relation: a
parent observer cannot call its child's private function. Descendant observers
and accessible `pub(super)`/`pub(crate)` functions retain their existing evidence.
The cross-file veto requires a certified default root, one ordinary module edge
and an exact declaration. Unknown attributes, `#[path]`, includes and unresolved
placement do not gain a new visibility verdict. An independent, already-admitted
helper witness survives the direct-relation veto; fallback affinity alone must
not restore the disproven relation.

Full evidence carries the indexed test target. Compact evidence intentionally
omits target details and preserves the five stage states and contradiction count.
Classified full cache generations change with these semantics.
Persisted entries also bind the producing analyzer's source identity, its
compiled language features and the availability reported by its linked
`ripr-contract`. Entries written without the linked component must recompute
because a dependency can enable a language independently of the analyzer.
Equal numeric generations do not authorize reuse between
different repair builds or language configurations. Admission checks that identity
inside file-fact envelopes, classified envelopes, shard manifests and individual
shards, even if old bytes are copied into a current key's location. A matching
current entry remains reusable; old schema generations still invalidate
independently of analyzer identity.
Local binding/shadowing and duplicate-import residuals remain separate open work
on #4680; these controls do not establish general extraction invariance or the
closure of follow-on #4681 through #4683.

### Stable Seam ID Rules

Seam IDs must be stable across runs and across input file walk reorderings.
Derivation rules:

1. **File path**: repo-root-relative normalized path (Unix separators, no
leading `./`).
2. **Owner symbol**: the fully qualified module/impl-qualified owner string.
3. **Seam kind**: the `SeamKind` discriminant string.
4. **Local coordinates**: byte offset or line/column pair of the seam origin
within the file. Byte offset is preferred for stability across formatting
changes; line/column may be used only if the syntax adapter already normalizes
whitespace. The byte offset is hashed as the offset the seam has in the
file's CRLF→LF-normalized text (#7203): a `core.autocrlf=true` checkout and
an LF checkout of the same commit must produce one seam ID, so a standalone
CR shifts nothing while each CRLF pair before the seam shifts the hashed
coordinate by one. The stored raw offset keeps rendering, span geometry and
placement indexed to the actual file bytes; only the ID reads the normalized
coordinate.
When two seams of one file, owner and kind start at the same origin (a
one-line `a > 0 && b < 3` condition and its first comparison `a > 0`), the
one with the shortest expression keeps the origin-only coordinate. Each
enclosing seam hashes `origin+extent`, where the extent counts the
non-whitespace characters of its expression, so both seams stay in the
inventory with distinct IDs (#16996). A seam that shares no origin never uses
the extended form, so its ID is unchanged.
5. **Hash**: a deterministic hash (e.g. FxHash) of the concatenation of the
above fields, encoded as a fixed-length lowercase hex string.

The hash must not depend on walk order, timestamp, or process ID.

### Relationship to ProbeShapeFact and Finding

- `ProbeShapeFact` (Voice A) is a diff-scoped, changed-line probe. It is a
*trigger* for analysis, not a repo-wide seam.
- `RepoSeam` (Voice B) is a repo-wide, file-scoped behavior seam. It may be
inventoried even when no diff is present.
- A `Finding` is a diff-scoped output. When a diff touches a seam, the
`Finding` should reference the seam by `SeamId` so that diagnostics and
packets can map back to the repo-wide inventory.
- `ExposureClass` values (exposed, weakly_exposed, no_static_path, etc.) are
diff-scoped classifications. They map to `SeamGripClass` through an explicit,
versioned table, not through type extension.

### Headline Count vs Visible-Only Mapping

The spec must define which `SeamGripClass` values count toward the headline
badge and which are visible but non-headline:

- **Headline eligible**: `ungripped`, `weakly_gripped`, `reachable_unrevealed`,
`activation_unknown`, `propagation_unknown`, `observation_unknown`,
`discrimination_unknown`.
- **Visible but non-headline**: `strongly_gripped`, `intentional`, `suppressed`.
- **Opaque**: `opaque` is visible in detailed reports; its headline treatment is
determined by the badge policy (currently non-headline for `ripr`,
`unknowns_test_efficiency` for `ripr+`).

The mapping table is versioned and lives in the spec, not in the badge
renderer.

### Weak Grip Requires Established Activation

`weakly_gripped` claims that tests which run the seam have a weak oracle or
pass activation values that miss a needed discriminator. That claim needs
activation evidence. When the activate stage is `unknown` (for example a
same-file relation only, or a boundary predicate with no observed activation
value), weak discriminate evidence or a missing-discriminator hint does not
produce `weakly_gripped`; the seam classifies `activation_unknown` and keeps
its missing-discriminator guidance. A seam with established activation and
the same evidence stays `weakly_gripped`.

When the repository report has a Rust owner call or error constructor,
it finds argument boundaries in code and reads the values from the
original source. A comma or closing parenthesis inside a character, byte,
string, raw string or comment (including nested block comments) belongs
to that text. In `over(/* ,10, */ "", 11)` the second input is `11`.
In `Err(Fault::Bad(')', "before"))` the message remains part of the
payload. A test matching `Fault::Bad(_, _)` leaves that message unchecked
(#21770). A quoted left operand followed by a comment and `<` still
starts a comparison. When checking the value of a bare call, the report
requires that call to fill the entire operand. Reading an input alone
does not establish that the test distinguishes a change at that input.

Repository activation and equality pairing read a whole decimal integer
argument with a primitive integer suffix (`100i32`, `-100i64`, `1_00u32`)
through the same literal-value reader used by diff boundaries. The source
argument keeps its explicit type; only the observed value is normalized.
This admission requires a complete digit/underscore token with a recognized
suffix, with unary minus allowed only for signed types. It does not scan a
numeric prefix from a cast, method, range, exponent or computed expression.
Ordinary typed assertions and the admitted proptest singleton property use
the same repository evidence path. Newly admitted typed ordinary rows must
also pass the existing free-owner binding authority, including raw-name,
module, type, import and competing-definition checks, before observed-value
emission and equality pairing (including identical-text arguments).
Ordinary associated/receiver owners retain their prior identical-argument-text
equality pairing after the existing call-kind projection. That compatibility
does not admit new typed scalar values for nonfree owners: different argument
text still requires the free-owner authority before using the added reader.
Every receipt-backed property candidate passes that authority before any
evidence stage, including value-insensitive direct-call activation. An unused
`Just` parameter cannot bypass it through literal-only call arguments.
The older unsuffixed ordinary rows and general resolver are unchanged. An
off-boundary value, opaque input or shadowed library name cannot borrow the exact
boundary's strong grade.
Full and sharded classified cache generations change with this reader; old
classifications cannot satisfy a warm read (#10839).

### Owner Opt-Outs (#14139, #15000)

The repo-scope formats (`repo-exposure-*`, `repo-seams-*`, `repo-badge*`)
withhold a seam whose owner cargo-mutants would skip: the owner function
carries `#[mutants::skip]` (directly or through `cfg_attr`), or it sits inside
an `impl` block, `trait` block, inline module or function that carries it, or
in a file whose inner `#![mutants::skip]` skips it. The decision is the one
diff scope applies to findings (`owner_opt_out::decide_in_file`,
RIPR-SPEC-0450), made once per production file at extraction, so `ripr check`
and the repo formats withhold the same owners. It shares diff scope's
fail-closed rules: only parser-backed attributes count, an owner the parsed
tree does not name exactly once on its `fn` line gets no enclosing scope, and a
`#[mutants::skip] mod name;` declaration is not followed into the module's own
file. Repo scope adds one rule of its own, from its line-based owner lookup: a
seam on a line another function starts or ends on keeps reporting. A same-named owner outside the skipped scope keeps its seams. Withheld
seams leave every count and are disclosed in `owner_opt_outs`
(`docs/OUTPUT_SCHEMA.md`, "Repo scope owner opt-outs").

Evidence: `crates/ripr/tests/repo_scope_enclosing_mutants_skip.rs` drives the
built binary once per enclosing kind (impl, trait, inline module, file) against
a byte-identical baseline, checks that diff and repo scope agree on the
skipped owner and its sibling with and without the attribute, and pins the
out-of-line `mod` bound in both scopes; `owner_opt_out.rs` unit tests pin the
same decision on parsed facts.

### Static-Language Boundaries

All static output must use the conservative vocabulary defined in
`docs/STATIC_EXPOSURE_MODEL.md`. Specifically:

- Forbidden in static output: `killed`, `survived`, `untested`, `proven`,
`adequate`.
- Allowed: `exposed`, `weakly_exposed`, `reachable_unrevealed`,
`no_static_path`, `infection_unknown`, `propagation_unknown`,
`static_unknown`, `strongly_gripped`, `weakly_gripped`, `ungripped`,
`activation_unknown`, `propagation_unknown`, `observation_unknown`,
`discrimination_unknown`, `opaque`, `intentional`, `suppressed`.

### Voice A vs Voice B Contract

- **Voice A**: currently-probeable production syntax shapes, diff-scoped.
Produces `Finding`/`ExposureClass` output. This is the existing analyzer mode.
- **Voice B**: first-class behavior seams + test-grip evidence, repo-scoped.
Produces `RepoSeam`/`SeamGripClass` output. This is the Campaign 4B mode.

Neither voice claims mutation adequacy. Real mutation testing (e.g.
cargo-mutants) is a separate calibration step that may compare static
`SeamGripClass` against runtime outcomes, but static output must never claim
mutation results.

## Required Evidence

Each seam entry must include enough evidence for a reviewer or agent to decide
what test is missing and why:

- seam ID, kind, file path, owner symbol
- related tests (name, file, line, oracle kind/strength)
- observed activation values when known
- missing discriminator hypothesis (e.g. "boundary value 100 never tested")
- reach evidence: does any test call the owner? With no related test, reach
  is `no` only when ripr established that no test path exists; an unresolved
  transitive, macro or trait-dispatch path makes it `opaque`, so the seam
  classifies `opaque`, not `ungripped` (RIPR-SPEC-0230). A related test
  tied to the owner only by sharing its file or module, by naming the owner
  in its own name or an import path, by calling a fixture-shaped helper, or
  (for an owner that is a function) by asserting a token the seam names, is
  not reach: when every related test is such a relation, reach follows the
  diff-mode rule, `weak` when something could run the owner unseen (a
  doctest or caller names it, a trait impl, a test macro, an unresolved
  transitive path) and `no` otherwise, so the seam never reads
  `strongly_gripped` from them (#5335). For any function, a mention on a
  line that starts with a plain `//` (with no `*/`, `"` or `\` before the
  mention and no `\` continuation above, which could make the line code
  inside a block doc comment), or on a doc-comment line directly after one
  opening backtick (`` /// See `kb()` ``, `` [`crate::kb()`] ``; a backtick is
  not a Rust token, so such a name is never code, in or out of a doctest),
  names nothing that can run (#19141 for a free function, #21271 for a method).
  Docs pulled in with `include_str!` may call any function, except that when
  every such doc in a file is exactly `include_str!("literal")` and ripr can read
  the file, its text counts like a source (`#[doc = include_str!("../README.md")]`,
  #21271): a README that never spells the name calls nothing.
  For a free function, a primitive-type spelling with no call
  paren where a type stands (`-> f32`, `as f32`, `x: f32 =`, `Vec<f32>`,
  `f32::MAX`) does not name a function called `f32`; a call in any position
  (`x < f32()`), any turbofish (`f32::<T>`), a spelling with a comment
  directly before or after it, every other doc-line mention (prose without
  the backtick as much as a doctest call), a string or block-comment line
  that does not start with `//`, a comment trailing code and every other position still count (#19141). A
  test whose name or file matches
  the owner keeps that proximity relation even when it also captures a call
  to a wrapper seam's converted callee: the callee call runs the callee, not
  the wrapper, so it must not lift a proximity test onto the callee-only
  `weak` reach path (#5335). Only a test with no name or file signal relates
  as `seam_callee_call`, and a call whose explicit qualifier names a
  different module than the wrapper's callee does not count as that callee.
  In diff mode, when every naming of the owner sits in the body of another
  production function, that function counts as what could run the owner only if
  something could run it: a chain of such callers that ends in functions no
  source names, or that only call each other, reads `no` (#21356). The chain
  is given up, and reach stays `weak`, at a naming anywhere else, at a caller
  named `main`, run by a foreign trait, with an attribute other than the inert
  built-ins or with a foreign ABI, at an item declared in a caller's body, at
  a naming in a macro other than the standard ones that run their arguments in
  place, and past 32 functions. A `self.name(..)` call in a type that declares
  its own inherent `name` does not name another type's method. The reach
  sentence names the functions through which a test can enter. The repo
  inventory keeps `weak` for such an owner.
- activate evidence: does any test supply the triggering input?
- propagate evidence: does the test observe the changed state downstream?
- observe evidence: does the test assert on the visible sink?
- discriminate evidence: does the oracle distinguish the changed behavior from
the original?

Related tests must keep `related_tests_total` as the full matched count while
ranking the capped `related_tests` array deterministically by relation
confidence, relation reason, oracle strength, activation-value overlap, file,
name, and line. Relation confidence and reason decide whether a test is likely
related; oracle strength and activation overlap only choose the best imitation
target inside otherwise equivalent relationships.

For parser-established inherent methods with a `self` parameter, a unique
workspace-indexed method name alone is not direct owner-call evidence: a
dependency type can have the same method. Diff and repository/compact consumers
require a syntax-backed bounded nominal receiver plus a real call expression and
the nearest still-visible simple local declaration. Comments on captured call
lines and declarations in expired inner blocks cannot supply that evidence.
An expired foreign shadow cannot hide a later call on a still-visible owner
binding. The scope-unaware text matcher must not veto that AST evidence or a
qualified unit variant such as `RenameRule::UpperCase`.
Standard assertion macro operands are parsed as expressions using the original
invocation's scope; diagnostic arguments do not supply receiver evidence.
Operand-local items, including value constructors and type-name binders, withhold
that outer-scope evidence. Only the parser's actual synthetic wrapper is exempt;
a same-named nested function is still an item refusal. A macro call in
expression position (`Cart::new(vec![1, 2]).total()`) declares nothing outside
its own expansion and leaves the operand readable; one that stands as a
statement of a block in the operand may declare an item, so it refuses (#21779).
Unsupported binding/pattern scopes and unresolved receiver value flow withhold
direct credit. Actual enum-variant receivers and public-library integration
calls remain admissible. This is an admission narrowing, not exact Rust type or
Cargo-target resolution: qualified types sharing a terminal name, constructor
return-type conventions, aliases and general factory/value flow remain bounded
limitations tracked by #7415. Trait dispatch and associated functions without
`self` retain their existing rules.

Repository direct inherent calls use the same complete owner refusal as diff
calls and helper last hops, including module-local type shadows. A nominal
receiver alone cannot override that refusal. Calls inside a nested item,
closure or async body are not calls executed by the enclosing test merely
because its syntax contains them. This execution boundary also applies inside
supported standard assertion operands: constructing and discarding an unpolled
future grants no direct or free-helper owner-call evidence. An executable outer
call beside that future retains its existing bounded identity. Invoked nested functions remain conservatively
unresolved by this bounded walk; their native mutation controls can discriminate
without receiving direct static credit.

A parsed `async fn` helper declaration supplies no execution credit at entry,
intermediate or last-hop traversal, including calls in standard assertion
operands. Resolving its declaration establishes identity, not polling. The
bounded traversal also withholds credit from explicitly polled futures rather
than inferring activation. Synchronous helper chains and real calls beside
discarded futures retain their existing admission; a synchronous helper with a
dormant async block is still eligible. Paired native controls keep unsupported
activation separate from runtime mutation discrimination.

For the existing bounded same-file helper chain, every admitted entry and
intermediate free-function hop must contain an executable call bound to the
candidate's actual module/function declaration. The existing helper-name graph
only supplies candidates. Caller-scope memos distinguish function names even
when declarations share a line; an ambiguous same-name/same-line lookup refuses.
Function type-parameter names also refuse borrowing a same-spelled module or
nominal receiver type, without resolving any type argument or value flow.
Explicit foreign paths, wrong imports, dormant local
helpers and unplaced bindings cannot borrow a same-named root helper's owner
credit. Genuine root/imported helpers and same-name inherent wrapper delegation
retain repository reach. Diff helper evidence remains conservative; repository
helper reach is not a new diff-helper claim. The executable-identity
fixtures and their paired native/full/compact/diff matrix pin this boundary.
Complete-source shadow queries reuse snapshot parse, inclusive lines and byte
ancestry. Answer keys retain the test name and both coordinates, requested name
and type-versus-trait kind, and owner file/name/start coordinate. Source replacement
invalidates the snapshot and clones start empty. Caller and assertion-operand
parses share only immutable syntax by exact bytes; executable scope, owner
resolution and the original macro invocation anchor remain per-query authority.
Malformed source, ambiguous owners and same-line test candidates retain their
conservative behavior. Performance measurements remain separate from correctness
controls; residual per-call work and unsupported semantic boundaries remain visible.

The verdict corpus keeps the accuracy cost of this boundary visible: arbitrary
`ByteSize::gb`/`ByteSize::kib` factories, rstest parameter receivers and bare
imported enum variants in table loops do not acquire identity from a unique
method name. Their runtime-discriminated truth and acceptable verdict labels
remain unchanged; a resulting `gap` is recorded as `false_actionable`, never
relabeled as correct test advice.

Related-test oracle semantics must explain what the oracle observes, what
discriminator remains missing, and which assertion upgrade would improve the
seam when the current shape is broad, smoke-only, or unknown. These semantics
do not change `oracle_kind`, `oracle_strength`, relation confidence, or static
classification; they make the existing oracle facts actionable.

A standard-crate glob that is a direct item of an inline module is resolved
against that module's own items only, so `mod core { pub use core::*; }` does
not shadow the real root and no longer makes every assertion macro ambiguous
workspace-wide; a binding of the root name in that module, or an item-position
macro call that may emit one, keeps the whole-file refusal.

An `extern crate` alias from one standard crate to another standard name
(`extern crate core as std;`, the common `no_std` shim, or
`extern crate std as core;`) is not a macro-binding site: every macro it can
bring is the standard one (#14390). The exemption holds only while the
manifest proves the aliased crate is the standard one, so a Cargo-renamed
`core`, an `alloc` alias (which has no such proof) and an alias of any other
crate (`extern crate other as std;`) still refuse.

`#[macro_use] extern crate std;` or `#[macro_use] extern crate core;` (the
`no_std` crate's `std` feature gate) is not a macro-binding site either: the
macros it imports are the standard ones the prelude supplies (#17106). The
same holds for `#[macro_use] extern crate alloc;`, gated or not, because the
`alloc` root exports only the standard `vec!` and `format!` (#20652). The
manifest must prove the root is the standard crate, so a dependency renamed to
`core` or `alloc`, an `alloc as std` alias and any other crate keep the
refusal. A binding site in an integration test, bench or
example root that Cargo's automatic discovery makes a crate, directly in its
directory or as `<name>/main.rs` (#22636), stays in that crate, as a binary root's does: no crate can depend on such a target, so a
wrapper macro there cannot rebind an assertion macro in the library's tests.

### Constructor-field observation linkage

For a `field_construction` seam, repo-scoped evidence may link an exact-field
observer through a bounded same-file or same-crate production caller graph when
all of these conditions hold:

- the test and production caller are in the same Cargo package;
- the caller chain resolves to the seam owner without a conflicting same-name
  owner mapping;
- the oracle kind is valid for a value seam; and
- the oracle structurally names the exact constructed field through a member
  access or record field/pattern.

An assertion on a sibling field, a same-named field reached through another
constructor owner, an unrelated test, or a token present only in prose does not
discriminate the seam. A destructured field asserted later only through a local
binding also stays weak unless producer evidence can link that binding to the
selected constructor result; token agreement alone is not value flow. When a
same-name caller can lead to multiple owners and no narrower path resolves the
owner, activation remains unknown and the
evidence record names `constructor_field_owner_ambiguous` with repair route
`analysis/constructor-field-observation`. RIPR must not choose one owner or
promote the seam from the ambiguous path.

Snapshot syntax and a matching field spelling alone do not establish an Insta
snapshot's expected bytes or bind the observed receiver to the constructor's
returned field (#8120/#8121). Such a `field_construction` observation keeps
discrimination weak rather than closing the seam, including when an expected
file is absent, stale, or only a `.snap.new` exists. Inline expected text does
not establish that another receiver's same-named field observes the owner.
This bounded admission rule does not read or qualify committed snapshots;
exact snapshot binding and projection remain separate work. Independent exact
field assertions can still supply strong discrimination. The delivered
expect-test equality-operand admission retains its existing behavior.

The same rule applies to a `return_value` seam (#8121): a snapshot oracle is
admitted by kind, but it discriminates the seam only when it names the owner
call or a plain, non-`mut` local last bound to a direct owner call (the call
itself, optionally followed by `?` or `.unwrap()`) in a block still in scope at
the assertion. A snapshot of another value in the same test, of a name that was
rebound, reassigned or shadowed by a pattern binder, or of a transformed owner
call, keeps discrimination weak. This is a static name-binding
check; it does not read committed snapshots or establish what the snapshot
bytes contain. Independent exact assertions still supply strong discrimination.

A `field_construction` seam whose related test already activates the owner and
weakly observes one constructed field on a parser-backed *direct* owner-result
binding emits a compatible `RequiredDiscriminator::FieldValue` missing fact
after that activation decision is known. The fact value is the seam's existing
field identity; the producer must not invent a concrete expected value. The
binding's initializer must *be* a captured call of the exact owner (a bare
identifier callee), not a wrapper, method, qualified path, helper-transfer, or
an expression that merely contains the call. Credit a later field read only in
the same supported function scope and only before shadow, reassignment, field
overwrite, or mutable escape — including a mutable borrow of the observed
field. The field must appear in the assertion's parser-backed condition or
compared operands, not only in a message or format argument, and not on an
assertion-local shadow of the binding. A same-name function defined or
imported in the test's module is not the production owner, and neither is a
local binding of that name unless that binding is itself the parser-backed
direct owner-result. A grouped nested-`super` import (`use super::diagnostics::{owner}`)
is the production owner only when the resolved module path uniquely matches
this seam's owner file; the same local name from a different module, an
unresolved import, or two cfg-ambiguous same-name owners stay non-ready. A
leading `::` path is the extern prelude, not a local module. Do
not treat every `super::` prefix as local. Exact owner-result
field equality stays
already-gripped and must not grow a missing fact. A name-related or
proximity-related test with unknown owner activation must not receive a missing
fact that would reclassify the seam as weakly gripped. Helper-transfer and
unresolved callees remain named limitations, not ready repair routes.

Diff-mode classification applies the same two identity rules, on test text
with comments and strings masked. A field read on a receiver does not observe
the constructed field when the nearest `let` of that receiver still in scope
at the assertion sets the field in a struct literal to a value not read from
the receiver (`let q = Quote { total: 99, ..q };`), or when an in-scope
`q.total = value` follows the owner binding; the `field_value` missing fact
then stays and the finding is not `exposed`. A value is fresh only when it
mentions neither the receiver, a binding derived from it or from another
owner call (by `let`, destructuring or plain assignment, transitively), nor the
owner call. A struct update that leaves the
field to its `..q` base, a value read back from the receiver (`total:
q.total`, a copy taken through a derived binding, or shorthand), a `let` or
assignment in a block that has closed, and an assertion text that occurs more
than once keep the credit. A
free-function owner whose name another indexed definition shares is not
`direct_owner_call` when every call of the name in the test is bare and a
`use` at the top level of the test body binds it, by the twin's full module
path, to exactly one twin in another inline module of the test's own file
(`use super::retail::*;` beside `wholesale::price_quote`); a named import beats
a glob. The import path resolves against the test's enclosing inline modules:
`self` and a bare path start at the test's module, each `super` steps out one,
and `crate` is the file root only in `lib.rs` or `main.rs`. The twin must be
the only same-name definition whose path ends in the resolved module path. A path-qualified call
of the name, a braced or renamed import naming it, an attributed (`#[cfg(..)]`) or `pub` import, an import in a nested
block or at module level, two globs,
`use super::*`, a path that names no twin or also the owner (a re-export), and
any same-name definition in another file (a file-backed module, another crate)
keep the existing relation.

## Non-Goals

This spec does not require:

- MIR-based or full trait-resolution seam detection (may be added later, but
initial seam kinds are syntax-backed).
- Real-time incremental seam inventory during editing.
- Automatic test generation from seam packets.
- Global suite scoring or test-deletion recommendations.
- Runtime mutation execution as part of the static inventory.
- Repository-specific seam suppressions in the first version (suppressions may
be added after the classification surface is stable).
- Changing the existing diff-scoped `Finding` output schema in a breaking way
(the schema may gain optional `seam_id` fields, but existing fields remain).

## Acceptance Examples

### Predicate boundary seam with missing discriminator

```text
Given a function check_discount that compares amount >= discount_threshold,
when ripr inventories the repo, then it emits a RepoSeam:

  seam_id: "a1b2c3d4..."
  kind: predicate_boundary
  owner: "pricing::check_discount"
  file: "src/pricing.rs"
  required_discriminator:
    - boundary value: discount_threshold
  test_grip_evidence:
    reach: true (test "test_premium" calls owner)
    activate: true (test supplies amount = 200)
    propagate: true (result reaches assertion)
    observe: true (test asserts on result)
    discriminate: false (no test uses amount = discount_threshold)
  seam_grip_class: weakly_gripped
  missing_discriminator: ["discount_threshold boundary value not tested"]
```

### Deterministic seam ID stability

```text
Given the same source tree analyzed twice with file walk order reversed,
when ripr emits the seam inventory both times,
then the seam IDs, order, and counts must be identical.
```

### Headline vs visible mapping

```text
Given a seam with seam_grip_class = strongly_gripped,
when ripr renders the repo badge,
then the seam appears in detailed reports but does not count toward the
headline seam-native unresolved-gap count.
```

## Test Mapping

The inventory tests check identity across line endings and traversal order.

- `crates/ripr/src/analysis/seam_inventory/tests.rs::inventory_seam_ids_are_stable_across_crlf_and_lf_line_endings`
- `crates/ripr/src/analysis/seam_inventory/tests.rs::given_same_files_in_different_walk_order_when_repo_inventory_runs_then_seam_ids_are_stable`

The original work items grouped tests by concern.

- `analysis/repo-seam-model-v1`: unit tests for `SeamId` stability,
`SeamKind` round-trips, `RequiredDiscriminator` construction.
- `analysis/repo-seam-inventory-v1`: golden tests for seam inventory output
against fixture repos.
- `analysis/test-grip-evidence-v1`: tests that evidence attaches to the
  correct seam and cites the correct related tests.
- `rust_repo_argument_punctuation` in the evidence promotion honesty corpus
  checks the live boundary value after a raw string, a false boundary value
  in a nested comment and a wildcard over a payload following `')'`.
- `analysis/test-grip-evidence` owner-result field facts: a weak direct
  owner-result field observation completes the producer-owned missing
  `field_value` fact after known activation; exact field equality stays
  already-gripped; wrapper, helper-transfer, shadow, reassignment, sibling
  field (as a weak observation), token coincidence, unknown activation,
  failed target authority, mutable field borrow, assertion-message-only field credit, assertion-local
  shadow, and same-name local or imported callees stay non-ready. A grouped
  nested-`super` import of the unique owner completes the route; a foreign
  module, cfg-ambiguous same-name pair, or leading `::` extern-prelude import
  does not. A
  refused DirectOwnerCall related test does not fall through to a Proposed
  target; an advisory related observer does not block an independently
  admitted proposal.
  When the only related test binds the direct owner result once, every
  other mention of the binding is a plain `binding.<other_field>` read
  ended by a closing delimiter, a separator or a comparison, logical or
  arithmetic operator (a call, turbofish, index, assignment, cast, further
  `.` chain or `..binding` struct-update base refuses), at least one such
  read appears in the condition of an `assert!` or in the compared
  operands of an `assert_eq!` or `assert_ne!` that starts on a line after
  the binding (appearing there, not deciding the assertion), and the test
  never reads the changed field (#13700), the same fact completes the
  route if the field's declared visibility reaches that test file (the
  binding's name in a string literal, a comment, a format or message
  argument, a `debug_assert!` or another value's field is not such a read;
  a sibling-field-only
  assertion is such a test, and an integration test's `use package::owner`
  import counts when the shared call-identity authority settles it on the
  owner); a strong or aliased read, a second candidate test, a binding passed
  elsewhere, shadowed or format-captured, any other mention of the owner's
  name in the test (a second call compared whole or snapshotted), a `use`
  alias of the owner anywhere in the test file, a changed field outside the
  owner's top-level return construction (a nested record such as
  `Wrapper { inner: Inner { .. } }`), an owner name imported from
  a rival module or crate, and a field the test file cannot name stay
  non-ready, as do a changed literal returned from an `async`, `const`,
  `try` or `gen` block inside the owner and a declared return type that only
  aliases the constructed struct. Only the test body is scanned: a helper,
  constant, macro or trait delegation defined outside it that calls the
  owner is not seen, and neither is an alias re-exported from the
  production crate (`pub use config::default_config as dc;`).
- `analysis/related-test-ranking-v2-stabilization`: tests that direct owner
calls outrank weaker relationship signals, strong oracles outrank smoke-only
oracles inside the same relation, activation-value overlap breaks remaining
ties, comment/string-only mentions do not match, and stable file/name/line
ordering remains deterministic.
- `analysis/oracle-semantics-v3-stabilization`: tests that broad error,
smoke-only, exact-value, and record-projected related-test oracles explain what
they observe, what they miss, and when an assertion upgrade is available.
- `analysis/oracle-semantics-audit-fixes`: tests that clear custom assertion
helpers keep exact-value semantics, opaque custom helpers stay unknown, and
duplicative equality assertions remain weak instead of overclaiming exact
value grip.
- `analysis/repo-ripr-classification-v1`: tests for `SeamGripClass`
classification rules and headline mapping.
- Weak grip requires established activation:
  `crates/ripr/src/analysis/seam_classification/tests.rs::given_activation_unknown_then_weak_evidence_is_activation_unknown_not_weak_grip`
  pins both directions of the rule, and
  `test_grip_evidence/tests.rs::boundary_with_unobserved_activation_is_activation_unknown_and_keeps_its_hint`
  pins it end to end from source.

## Implementation Mapping

- `crates/ripr/src/analysis/seams.rs` defines seam evidence.
- `crates/ripr/src/analysis/seam_inventory.rs` builds the inventory.

Planned implementation work items (historical; retired from `.ripr/goals/active.toml` in #1701):

1. `analysis/repo-seam-model-v1`: introduces `RepoSeam`, `SeamId`, `SeamKind`,
`RequiredDiscriminator`, `TestGripEvidence`, `SeamGripClass` as crate-private
types.
2. `analysis/repo-seam-inventory-v1`: walks production Rust files and emits
`Vec<RepoSeam>`.
3. `analysis/test-grip-evidence-v1`: attaches per-seam evidence records.
4. `analysis/repo-ripr-classification-v1`: classifies each seam into
`SeamGripClass`.
5. `output/repo-exposure-report-v1`: renders Markdown + JSON repo report.
6. `lsp/repo-seam-diagnostics-v1`: surfaces ungripped seams in the editor.
7. `lsp/seam-evidence-hover-v1`: hover renders evidence path with cited tests.
8. `context/agent-seam-packets-v1`: agent packets carry seam + grip + missing
discriminator.

Explicit per-seam CLI `packet.next` instructions bind commands and artifact
writes to the selected repository root. Standalone packets include the static outcome
producer before verify and receipt. Prepared repair packets instead advertise
the durable after-phase continuation and leave incompatible manual steps null;
the existing edit cage and authorization checks remain authoritative. Each
seam packet states the edit cage its repair will enforce — `allowed_edit_surface`
derived from the same recommended target the cage authority consumes,
`forbidden_files` (the production file whose behavior changed), and
`must_not_change` with the explicit terminality warning — so the disclosure
cannot drift from enforcement (#4330). A packet for a single relational predicate boundary (`<`, `<=`, `>`, `>=`) also carries an advisory `proof_obligation` (#11551): the written predicate and operands verbatim, boundary witness relations, a symbolic property skeleton and its limits. It changes neither the class nor whether a repair is offered, and any other shape omits it. The `next` snapshot recipes are single
plain commands without a POSIX-only directory prefix; the loop's `ripr`
commands create their own artifact directories. The
prepared command pins the published exact attempt selector; a finished attempt
cannot resume a later attempt for the same seam. Explicit seam-based continuation
still refuses ambiguous awaiting attempts. Portable bulk packets retain their local
compatibility recipe. The standalone manual recipe assumes no retained durable
workflow. Resume a matching awaiting attempt by its published exact selector;
otherwise begin a fresh durable Before route for the selected seam, preserving
retained attempts and receipt binding.
Per-packet canonical/evidence commands remain outside this bounded claim.
See `docs/OUTPUT_SCHEMA.md` for the additive fields and
static evidence boundaries (#4000).

## Later Amendment

RIPR-SPEC-0236 (2026-10-04) owns the order in which `classify_seam` maps
stage evidence to a grip class, and numbers the rules other specs cite
(rule 1: reach `no` gives `ungripped`; rule 2: any `opaque` stage gives
`opaque`). In that order only `weakly_gripped` needs established
activation (`activate == yes`); `reachable_unrevealed` does not.

## Metrics

Proposed metrics to track as the implementation lands:

- `seam_inventory_count`: total seams inventoried per repo.
- `seam_kind_distribution`: count per `SeamKind`.
- `seam_grip_class_distribution`: count per `SeamGripClass`.
- `ungripped_seam_count`: seams with no meaningful test grip.
- `stable_id_collision_rate`: collisions per seam inventory run (must be zero).
- `seam_to_finding_link_rate`: percentage of diff findings that reference a
known `SeamId`.
