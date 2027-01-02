# RIPR-SPEC-0001: Static Exposure Loop

Status: accepted

## Problem

Developers and coding agents can change Rust behavior while leaving tests that
execute nearby code but do not discriminate the changed behavior. Coverage does
not identify that oracle gap, and real mutation testing is often too expensive
for live draft feedback.

## Behavior

The opt-in `json-terse` profile retains finding identity and outcomes while
replacing eligible repeated evidence strings with collision-free legend codes
only when each value's JSON-escaped byte savings pay its complete standalone
legend cost, independent of encounter order. The selected set shares the field
overhead once; marginal byte savings alone do not admit an entry. The 24-byte
threshold is UTF-8 length, which may differ from schema character length. Singletons
stay inline. Its marker is always emitted; token cost and overall byte savings
are not guaranteed. A finding-level `observed_values` or `missing_discriminators`
array is omitted only when it is non-empty and equal to the same array in that
finding's `activation`, and each omitted alias name is listed once in
`dropped_aliases` so the value is restored from `activation`; unequal, empty or
activation-less copies stay verbatim. `canonical_gap_id` is likewise omitted
when it equals `canonical_gap.id`, and `evidence_stages` when it is exactly the
basis-free five rows `ripr` yields; both are listed in `dropped_aliases`.
Exact observed-value or flow-sink object rows repeated at least twice within or
across findings may be emitted once in document-level tables when the
integer-index encoding is byte-profitable; each use is the row's zero-based
table index and restores by lookup. The precise fields, alias behavior, table
admission, and decoding rules are specified in [Output Schema](../OUTPUT_SCHEMA.md#json-terse-semantically-compacted-check-json).

Given a Rust/Cargo workspace and a diff, `ripr` identifies changed Rust behavior,
creates mutation-shaped probes, and reports whether current tests appear to
contain a discriminator that would notice if that behavior were wrong.

The loop is:

```text
changed behavior
-> static probe
-> related tests
-> RIPR evidence
-> missing or weak discriminator
-> recommended targeted test intent
```

The explicit `check --diff FILE --output-dir NEW_DIRECTORY` output-set adapter
enters that diff pipeline once and projects native badge JSON, detail JSON and
human output with their existing policies and presentation context (#8169).
Its bounded input-custody observations and final manifest prevent admitting a
successful complete output set after observed input drift or render/write
failure. Native analysis/refusal states and exit behavior remain authoritative;
publication completeness cannot imply analysis completeness. The output-set
contract and its supported input boundaries are in
[Output Schema](../OUTPUT_SCHEMA.md#native-diff-output-set).


A changed line that only opens or closes a block (`}`, `});`, `} else {`,
`else {`) seeds no probe when its contiguous changed run also holds a
behavioral line and every block it closes was opened inside that run, as
with the braces of a newly added function or branch. A structural line that
closes a block opened outside its run (a lone inserted or removed
`} else {`, or one inserted with other lines between existing statements)
moves existing code between branches, so it keeps its probe and the change
never reads as "no behavioral candidates" (#4216 row 5). The one exception is
a braces-only added line outside every indexed function span (#10090, below).

A changed Rust, TypeScript or Python line that only gains or loses the comma
after a list element has no behavior of its own and creates no probe (#21212).
The removed and added texts must be equal except for that one comma, and the
reader must find the bracket that holds the element within 200 lines. On the
side without the comma the next code must be a closing bracket: before another
element a comma splits a value, as between two adjacent Python strings. A line
keeps its probe when the comma could make a tuple (a parenthesis that is no
call or parameter list, or a Python subscript), when the bracket belongs to a
macro call, a line of a project's own macro or a TypeScript block (where a
comma joins two statements), when `>` follows, and when a line in between
cannot be read on its own: a string or block comment over several lines, a
template or raw string, or a `/` in TypeScript. So does a line inside a string or
comment that spans lines, where the comma is text. The file is read from its top
to know this, and once the reader loses its way every later line keeps its probe.

For Python, a line in a multiline string can hold both data and code
(#21928). A line starting with `#` inside a returned string can change the
value. Compare the string content on each side, including its indentation.
Keep a changed data row even beside a renamed private name. Leave a real
comment after the closing quote out of that comparison. In an f-string,
spacing in a field can be invisible or printed by a debug field. When
fields or escapes make the spelling ambiguous, swap just that row's
text in the token. When the old spelling already shows a change, check
whether an extra `#` affects the new token. A real field comment leaves
the tree unchanged. If the spellings are equivalent or only a comma
changed, the hash can still switch between printed text and a field
comment. Check both original roles, even when the hypothetical swap
cannot be parsed. A field comment cannot carry deleted data. The
deleted-statement rule in RIPR-SPEC-0156 applies. If either role cannot
be verified or the per-file allowance runs out, this role check leaves
the previous classification in place.

The extra comparisons share a 1 MiB allowance per file. In a triple-quoted
f-string, a plain row after the final brace can still be identified as
printed text when there is no room for another parse. Check that boundary
on each side. To compare an earlier row, omit the same complete plain rows
at the end of both temporary strings. Keep every field, escape, embedded
quote, the newline before the cut and the closing quotes. A replacement
with a quote or backslash needs the whole token.

First reserve space for comparisons in the same order and at the same
full token sizes as before. After the last role check, use the bytes
saved by omitting plain text to revisit rows that did not fit. A shorter
comparison must never crowd out a later finding. If neither the string
boundary nor a comparison establishes a row's role, leave its previous
classification in place. Findings use the original lines and byte spans.

When a line gains or loses only a trailing comma, the reader
checks the comma and its insertion point against each file's string tokens.
If the comma is data, the edit keeps its own source line, even beside a
changed value or when the text looks like a comment, bracket, parameter or
annotation. A real comment, docstring or type-only block stays quiet on its
own side. When a docstring replaces a returned value, the old data belongs
to the base revision under the deleted-statement rule in RIPR-SPEC-0156.

A comma inside an f-string field or after closing quotes can be a Python
separator. To skip it, toggling that comma alone must preserve the parsed
statement on **each** side, ignoring source positions. A debug field that
prints its own expression, a new tuple or a split string keeps its finding.
If either check is inconclusive, this rule cannot dismiss the edit.

A line that Git reports as both removed and added inside one replacement block
seeds no probe on either side when its text is byte-identical (leading
whitespace included, since it is content inside a multiline string), occurs
exactly once on each side of the block, contains an alphanumeric character,
does not begin as a continuation (`.call()`, `&&`, `?`), and sits under the
same nearest opener on both sides (#8389). The whole block keeps its probes
when paired lines change relative order, when an unpaired line opens or closes
a block, when a paired line crosses an edited line (unpaired removed lines
before it and unpaired added lines after it, or the reverse), or when any line
of the block carries a comment delimiter (`/*`, `*/`) or an odd number of `"`.
Only `name: value,` field lines may cross an edited line, since they may move
within their literal. Text is compared exactly apart from a trailing `\r`.

A `match` rewritten as `let ... else` (clippy `manual_let_else`) keeps its
diverging statement: a removed single-line `None => return R,` arm and the
added `return R;` seed no probe on either side when the `match` scrutinee and
the `let ... else` scrutinee are the same text, the added statement is the
first added line after its opener, and each text occurs exactly once in the
window (#14428). The added pattern must use the unqualified spelling
`Some(...)`, with no space before the opening parenthesis. An added
`let None = option else {` diverges on the opposite variant. The pairing
also leaves `Option::Some(x)` and `Some (x)` unpaired. All three forms keep
both probes (#14498). A changed scrutinee, a changed return value, a multi-line
`None => { .. }` arm, or a repeated statement keeps both probes. A pattern
that itself holds ` = ` inside a string literal (`let Some("a = b") = s else
{ .. }`) is not split from its scrutinee, so it fails closed and both probes
stay; `a_pattern_with_an_equals_sign_never_pairs` pins that limit.

A changed `struct`, `enum`, `union` or `trait` header that opens its body on the
same line (`enum Operator<P, Q: Ord + Copy> {`, with any visibility or `unsafe`
prefix) declares bounds and runs nothing, so it is one `static_unknown` probe
like an `impl` header, never a `field_construction` probe: the generic bound
only looks like a field `name: Type` (#9170). This holds only when the header
has no expression or macro descendants: a const-generic default
(`<const N: usize = { capacity() }>`), an array length call or a macro keeps
its call probe. A one-line declaration whose body follows the `{` stays
probed, and `union` is a header only before an identifier (`union = Bits {` is
an expression).

An equal-sized replacement with no retained long identifier token does not
seed a second historical finding when an emitted candidate probe of the same
family already represents that exact old line (#7807). A number is not an
identifier token however many digits it has, so `n >= 100` moved to `n >= 200`
is one finding (#23132). Pairing uses the Git
block's old/new coordinates and requires faithful `before`/`after` evidence:
the candidate covers the whole added line, or a byte-aligned cut of the old
line equals its `before`. A whole old line attached to a smaller constructor
does not establish that every edit was represented. Uneven blocks, unrepresented
families and ambiguous edits retain historical evidence. This rule changes
removed-side reconciliation only; parser selection and constructor identities
remain separate authorities.

A change confined to one range expression or range pattern whose values feed an
absorbing consumer (a method on the range's chain outside the length-preserving
set such as `sum`, `contains`, `find` or `take`, a `for` header, or a match range
pattern) reads infection `yes` only when an `assert_eq!`-family or bare boolean
`assert!` holds a bare literal call of the owner (or its `.await`) whose folded
result differs between the old and new range (#14419), compared against a
literal equal to the current result. A helper, or a binding that is reassigned or
read elsewhere, could move in lockstep with the owner, an `#[ignore]` test never
runs, and a `#[should_panic]` test can pass on both versions, so none earns credit. A relational or
`assert_ne!` check at such an input, or every asserted call agreeing on both
versions, reads infection `weak`. The second case is not claimed for an
equivalent rewrite or when the owner has other callers. A range handed to a call
(`Iterator::sum(0..n)`) is gated like an absorbing method, `v.get(a..b)` and its
unchecked or mutable forms slice like `v[a..b]`, and an assertion that
never runs (a literal-false block, an uncalled closure, after a `return`, even
on the same line as live code) reads nothing. An assertion inside code that may
run zero times or not at all (a nested `fn` or `macro_rules!`, a closure, an
`async` block, an `if` or `match`, a `for`, `while` or `loop` body, or a
`#[cfg]`-gated statement) reads nothing too (#14538). A line where several
ranges change at once is gated unless every changed range keeps a
length-preserving reading with no range nested inside it. An edit inside a
macro input (`matches!(n, 1..=5)`) or on a line that does not parse is gated
when a range's written endpoints or operator differ between the versions
(an edit beside the ranges, or a change in how many ranges the line holds, is
not gated), and a
moved char endpoint
(`'a'..='z'` to `'b'..='y'`) is gated like an integer one (#14538). Any other gated change, including an input ripr cannot fold, reads
`unknown`, except a moved match range pattern: whenever the fold does not
establish what the tests see (arms it cannot read such as `&str` results, or
rebound assertion macros), it keeps the ordinary arm-routing reading (#5992).
So `(0..n).sum()` to `(0..=n).sum()` tested only by `sum_to(0)` is not
`exposed`. A `sum` or
`product` folds only when the owner's return type is written as a fixed-width
integer (`u8` to `u64`, `i8` to `i64`) and no cast follows it; an unresolved
alias such as `type Byte = u8` or a cast could wrap to the old value, so it is
not folded. A test whose body
rebinds or imports the owner's name supplies no separating input. Ranges feeding
length-preserving chains (`.iter().map(..).collect()`, slicing, `.len()`,
`.count()`) keep the ordinary reading, since an element more shows at every
non-empty input. A set collect or an input where both ranges are empty is the
known limit there.

A free owner whose whole body is one single-line tail that is a parameter,
bare on one side of the diff and under one prefix `-` (a signed `i8`-`i64`
parameter) or `!` (a `bool` or primitive integer parameter) on the other,
gets the owner's return as its flow sink (#14815), but only when, inside the
owner's span, the diff adds exactly that tail line and removes exactly its
positional counterpart, so the base-side owner is the current owner with that
line restored; the paired removed line alone never stands in for the old
owner. The base-side item must be the one the shared base-owner identity
verifies as the same function (same qualified path and attributes, unique
under that path on both sides, no added line on its signature or an
enclosing header, no changed `mod` declaration on its module chain), and
that item must equal the current one with the tail line restored. A `cfg`
on the function, an enclosing item, the file or a `mod` declaration on its
chain, or any `#[path]` module declaration, refuses, so a swapped module,
`#[cfg]` twin or `#[path]` target cannot supply another function's body.
The identity also reads the gates outside `mod` declarations and the
function's own body attributes (see "Base-owner cfg gates" below). As a
second layer, the reading also refuses when the index holds another function
of the owner's name, or any indexed file renames an import to that name,
calls `include!`, or defines a `macro_rules!` that may emit a module or such
a function.
The parameter and return types must be the same unshadowed primitive.
`!` differs from its operand at every input, so the ordinary infection
reading applies. `-a` and `a` agree at `0`, so infection reads `yes` only when
an exact assertion pins a bare literal call whose folded result differs
between the base-side and current owner, or every owner call in every related
test that names it is such a literal call; agreeing asserted calls read
`weak`, and an argument ripr cannot fold (a local, a loop row, a constant)
reads `unknown`. So `-a` to `a` tested by `assert_eq!(f(0), 0)` is not
`exposed`.
Such a literal call counts only where it runs: a call in a closure, nested
`fn`, loop, branch, `async` block, `let`-`else` `else` block, `cfg`-gated
statement, after a `return` or
after a statement that always diverges on a constant (a `let`-`else` whose
one-variant pattern cannot match its literal value, a literal `Err(..)?` or
`None?`; RIPR-SPEC-0231 rule 8) refuses the reading. So does a call in the
right operand of `&&` or `||` (unless the left operand is the literal `true`
or `false` that always evaluates it), and a call in the input of any macro
other than `vec!`, `dbg!`, the `assert*` / `debug_assert*` family and the
`format!` / `print!` / `write!` family, because that input is token text
(`stringify!(f(5))`). An assertion macro evaluates only its operands (one for
`assert!` / `debug_assert!`, two for the `*_eq!` / `*_ne!` forms) and formats
any message only when it fails, so a call in the message arguments refuses
(`assert!(true, "{}", f(5))`) while a call in an operand still counts. A call
in a `let`-`else` `else` block refuses; one in its initializer still counts. An evaluating macro's input that holds `&&`, `|`, `?`, a
nested macro or a control-flow keyword refuses too, even when the call would
run (`assert!(true && f(5) == 5)`), because the parser does not read inside
macro input (#14968).

A predicate whose `if` (or `else if`) condition became the literal `true` or
`false` reads its infection from the two owner versions (#14816), but only
for a free owner when, inside the owner's span, the diff replaces exactly the
condition's line and nothing else, and the two lines differ only by that one
condition: a bare bool literal on the current side, and on the base side a
single-line condition that is not itself a bool literal and holds no `let`
(an `if let` pattern binds and tests, which a literal cannot stand in for). A
condition spanning lines, two conditions starting on one line, or an
attribute in the owner's body refuses. The base-side item must pass the same
base-owner identity the unary-tail reading uses (same function, not
`cfg`-gated, equal to the current item with the line restored), and the
reading refuses when another function, import rename, `include!` or
`macro_rules!` may answer the owner's name. The infection stage then folds
both versions at the related tests' literal calls: `yes` when an exact
assertion pins a call whose folded result differs, or every owner call in
every related test that names it is such a call; `weak` when only a
relational or inequality assertion separates them, or every asserted input
already took the forced branch on the base side; `unknown` when the fold
cannot read an argument, the condition or the body, or the workspace rebinds
an assertion macro. An ignored or `should_panic` test supplies no reaching
call. Infection credit does not confirm the predicate's reveal pairing, so an
exact pin at a separating input stays `weakly_exposed`, not `exposed`.

A boundary input earns no predicate credit when both versions answer alike at
every call the related tests make. The comparison reads integer, `bool` and
`char` arguments (a `char` as its code point, #21280), locals that hold one,
and the rows of a constant table, which must all agree (#21302). When the
owner returns something the fold does not evaluate, such as a string, an
`Option` or an enum, the changed condition alone is compared (#21311). That
needs a condition over unchanged integer and `char` parameters and an owner
that does not call itself. Anything unread keeps today's reading.

A removed line that is one bare literal (a number, `true`/`false`, or one
quoted string or char, optionally followed by `,` or `;`) adds no removed-side
`static_unknown` probe when its positional replacement in the same block
already carries a modeled-family probe whose `before` is that literal
(#14325). That probe judges the replaced value; a base-side catch-all would
keep verification refused for code no test can reach. An equal literal
deleted with no replacement keeps its own probe.

A changed line that lies wholly inside a statement (`let`, expression
statement or item) of a closure or `async` body nested in a multi-line
returned expression is a statement of that body, not part of the returned
value (#14192). A trailing comment on the line does not count. Examples are
`let doubled = item * 2;` inside `with(|| { .. })`, inside
`Box::pin(async move { .. })`, or inside an `async { .. }` tail. The
`return_value` and `error_path` shapes of the outer expression do not select
it, so it reads the families the same statement reads in a function body or a
plain `if` tail block. A `return` on that line keeps its own narrower shape.
The nested block's own tail expression, a method-chain link and an argument
line are part of the returned value and keep the outer shape. A shape or line
the parse cannot place keeps the earlier selection.
Known under-credit: the rule is syntactic, so a `let` that feeds the nested
tail (`.map(|x| {\n let y = x + 1;\n y\n})`) reads as the same statement
in a function body does, not as the returned value. The lexical fallback
that classifies such a line still reads its text the way it reads any
function-body statement (a `?` reads `error_path`).

A changed `if` that sets a local which the function returns reaches the return
value when the branch always changes that local (#21472): it replaces a literal
by a different one, adds or subtracts a nonzero integer literal, or appends to
a list or string that the function builds, and nothing else can undo it before
the tail. `let out = if c { 2 } else { 1 }; out` reads alike. A branch that may
leave the value as it was, such as the clamp `if n > 50 { out = 50; }`, is not
read this way.

A test can still read a part that both versions share: `f(5).len() > 0`, or
`f(5).min(10)`. So where a call takes the changed input, the propagation is
credited only when an assertion compares a value that is known to differ
between the versions. Otherwise the finding stays `propagation_unknown`.

### Base-owner cfg gates (#15003, #14952)

A claim that compares a changed function's old and new body reads the
base-side item through the shared base-owner identity, which reports whether
a `cfg` or `cfg_attr` may compile the function out or swap it for a twin. A
claim that sees that gate does not credit the function, so a test that runs a
twin, or a function that no build compiles, never reads `exposed`,
`weakly_exposed` or `reachable_unrevealed` with propagation credited from the
changed body. Throughout, a `cfg_attr` counts only when it may change code:
one whose conditional attributes are all plain lint levels (`allow`, `warn`,
`deny`, `forbid`, `expect`), `doc`, `no_std`, `deprecated`, `must_use`,
`inline` or `cold` is no gate, so a crate root's
`#![cfg_attr(not(feature = "std"), no_std)]` keeps its functions comparable
(#15274). A `cfg`, `derive`, `path`, nested `cfg_attr`, path-qualified or
unlisted attribute, or a raw `r#cfg_attr` still gates. The
identity reports a gate when any of these holds:

- a `cfg`/`cfg_attr` on the function, an enclosing item or the owner file, or
  an inner attribute of the function's own body (`fn f() { #![cfg(..)] .. }`),
  which Rust applies to the function itself (#15003);
- a `cfg`/`cfg_attr` on a `mod` declaration named like a component of the
  owner file's path, on an item enclosing one or on its declaring file, or any
  `#[path]` declaration;
- a `use` item (not emitted by a macro) with its own `cfg`/`cfg_attr`, or a
  `pub` one under a gated item or file, whose leaf or rename is the owner's
  name, a name in the self type or trait of an enclosing `impl`, or an
  enclosing `trait` or inline module's name (`pub use real::Thing;` beside
  `pub use fake::Thing;` swaps `Thing::ready`), or which may alias a module
  named like a component of the owner's path, enclosing inline modules
  included: by its last segment (`use a::imp;`), a rename or the segment it
  renames (`use real as imp;`, `use crate::{real as imp};`), or any segment
  of a glob or `self` import (`pub use crate::real_impl::*;`; #14952,
  #15035). An intermediate segment of another leaf only names the module
  that leaf lives in (`#[cfg(test)] use crate::real::Helper;` does not gate
  `src/real.rs`). Two gated imports are not gates. One rooted at a sysroot
  crate (`std`, `core`, `alloc`, `proc_macro`, `test`) in a module whose
  items cannot shadow that root (no item, `use`, `extern crate`, non-sysroot
  glob or macro call naming it) names that crate, unless an `extern crate ..
  as` anywhere in the workspace (an item, or macro tokens spelling one)
  renames a crate to a sysroot name (`extern crate self as std;`). A private
  `use super::name;` directly inside a `#[cfg(test)]` module in which
  nothing else can bind `name` (no other `use` binding it, no glob but
  `super::*`, no item or `extern crate` naming it, and no module-level macro
  call, which may emit the import) binds `name` to the parent's item or to
  nothing. Every other root (`crate`, `self`, `super`, a module or any other
  crate name) counts as crate-local, since telling a third-party crate from a
  workspace package would need the manifests;
- the owner file is not a crate root and no out-of-line `mod` declaration is
  named like its module (or no module is named like a directory above it),
  as for a file reached only through `include!` (#14952). A
  crate root is `src/lib.rs`, `src/main.rs`, a file directly under `src/bin`,
  `tests`, `examples` or `benches`, or such a directory's `x/main.rs`; its
  `x/mod.rs` (`tests/common/mod.rs`) is module `x` of a sibling root, and a
  library's `src/bin.rs` is module `bin`, and a root below another `src`
  directory (`src/a/src/lib.rs`) reads as a module named by its stem when
  some module named `src` is declared (#15035);
- an `include!` (a call whose macro path ends in `include`, a comment before
  its `!` included) whose literal path, resolved against the including file's
  directory, is the owner file (compared case-insensitively); a literal that cannot be resolved (absolute, or climbing above
  the including path) gates the owner file's stem by name. An `include!` of
  one `concat!` call gates, by name, the stem of the `.rs` path `concat!`'s
  trailing string literals spell, joined (`"/src/re", "al.rs"` spells
  `/src/real.rs`), and every owner otherwise: any other macro argument
  (`include!(src_file!("unused.rs"))`), arguments not ending in a literal, a
  literal with escapes, or a run after another argument that spells no `/`
  (#15035). A bare `concat!` is trusted only while no file of its package
  (any file once one mentions `macro_export`, or once a `#[path]` may move a
  file between packages) may bind a macro named `concat` (`macro_rules! concat`, `macro concat`, `as concat`
  in an item or macro tokens, a `use` leaf named `concat`, or any
  `#[macro_use] extern crate`; a glob bringing one in is not read), and a
  `core::`/`std::` qualified one only while nothing binds `core` or `std`
  (an `extern crate .. as`, a `use` leaf or rename, or a `mod core`);
- a `macro_rules!` transcriber or `macro` body that may emit an out-of-line module (`mod`
  followed by a name and no `{` body), an `include!` or a `#[path]`
  (`path =`), and the owner file is not a crate root of the package that
  defines the macro (the directories above its anchor), or of any package
  when it is exported (`#[macro_export]`, or a `macro` with a visibility); a
  macro emitting only inline `mod name { .. }` modules is not a gate.

A diff that adds or removes any of these refuses the identity; touching an
attribute of an item enclosing a gated `use` or `include!` (removing
`#[cfg(not(test))]` from a `mod api` whose `pub use` is unchanged) counts.
Two changes are narrowed to what the unchanged reading gates: a touched
sysroot rename refuses only owners a gated sysroot-rooted `use` (either side)
names, and a touched module-emitting macro does not refuse a crate-root owner
(#15035). Names approximate the module chain, so a name can only gate more
owners than the exact chain would, except for these name-coincidence limits:
a module of the same name in another directory satisfies the declaration
check for a file reached only through a renamed `include!`, or only through a
`mod` inside a macro call the reading cannot expand; and a package scope is
read from the path layout (a non-exported macro reaches every target of its
package, no other).

Gates outside an attribute on the item itself are read too (#15037). In a
`cfg_if!` call, matched by its last path segment, each branch gates the `use`
and out-of-line `mod` items in it, as the branch's attribute on the item
would. In a `macro_rules!` or `macro` definition, a gated `use` in a
transcriber gates the names it spells. The definition is read, not its
invocations, so a macro nothing invokes gates those names too. A gated alias of
an inline module also gates what that module re-exports with `pub use`, named
or through a glob. When a mode indexes only part of a package, its other files
are read for these gates alone, from the same committed or worktree content as
the indexed ones. They can only add gates. A run records the bytes it read, so a
later change to one makes the findings stale, but such a file is not an analyzed
source: the editor never takes it for a file the snapshot covers. Past 64 such
files with a possible gate, or when one cannot be read, no owner is credited.

Not read: a module or re-export emitted by a procedural macro; a private `use`
gated only through its enclosing module; a gated `use` whose name reaches a
macro as an argument; a plain `use` emitted by a macro call that itself carries
the `cfg`; a gated alias of a module in another file that only re-exports the
owner; an `include!` whose path a forwarding macro passes through its arguments
(a macro-emitted item); and an `include!` through a renamed macro (`use
core::include as inc;`), whose owner file is still gated when no `mod` declares
it. These limits can credit on either tail path.

When a test calls a changed trait default through a `const` or `static`,
a single-name block, literal array index, or numbered tuple field can select
the overriding receiver (#17315). The reader binds the name to a visible declaration and uses the selected
value's concrete nominal type declared beside that constant. The other
field of a heterogeneous tuple can keep the default. A local binding, an
imported alias, an erased type, or a user-defined indexing operation
supplies no such proof.

## Required Evidence

Parser-confirmed Rust where clauses and generic type/lifetime bounds without
expression or macro descendants are compile-time syntax, not runtime field
construction (#7251). Declaration-only changed lines retain `static_unknown`
probes. An inline bound may use its enclosing struct, impl or type-alias item
as declaration authority only when the whole changed line is contained by that
item and the item has no expression or macro descendants. Const expressions
and macro types retain existing fallback evidence.
A named field declared inside an enum variant, or a whole one-line variant with
named fields, is likewise a type declaration (#8999): it stays one
`static_unknown` probe, while a variant constructed in a body keeps
`field_construction`. A discriminant, macro syntax or expression inside the
variant, or a shared line, withholds that authority. A deleted-only struct or
enum-variant field declaration gets the same authority on the reconstructed old
source (#9183): the removed line must equal the old source line and sit wholly
inside one field or variant declaration, and it then yields one `static_unknown`
probe instead of a removed-side `field_construction`. A removed constructor in
a body, discriminant, macro-typed field, shared line, or failed old-source
parse keeps the lexical probe, and an edited field keeps its before/after pair.
Real expressions on a shared line
keep their existing parser-owned runtime probes. Comments, strings and macro
token trees cannot establish declaration authority. Removed bounds require
old-side parser context and local source roles reconstructed from the diff.
Candidate line coincidences cannot exclude old production bounds or admit old
test bounds. External module/include exclusion retains resolved candidate-index
composition authority. Test attributes use the shared normalizer and active
harness registrations; external parent edges, configuration and Cargo manifests
are not reconstructed.
Unavailable or malformed source retains existing uncertainty rather than
borrowing a candidate line.
A field line of a `struct` declared inside an item macro (`pin_project! { pub
struct X { buffered: Option<u8>, } }`) is also a declaration (#10268), on the
added side and the reconstructed old side alike. The macro body is an opaque
token tree, so the line counts only when it is plausibly `name: Type,` and its
owner is unambiguous: every token sits directly in a `{ .. }` tree that is the
direct input of one macro call (not a macro nested in a macro), is preceded in
that tree by a `struct` header (searched to the tree boundary, failing closed at
a top-level `,`, `;`, `=`, or a `fn`/`impl`/`enum`/`trait`/brace owner), and is
followed only by the tree end or another item. The line's tokens must come from
an allowlist of type syntax: identifiers and paths, lifetimes, balanced `<..>`,
a reference `&` or raw-pointer `*const`/`*mut` prefix, `dyn`/`impl`/`fn`/`for`/
`mut`/`const`/`unsafe`/`extern`, `->`, `pub` with `(crate|super|self|in path)`,
`+` joining bound names, a paren group only as a `fn`/`Fn*` argument list or
tuple type, and a bracket holding exactly one non-empty element type (no comma
outside `<..>`; `[]`, `[;3]` and `[T;]` are not types) whose length, if any, is a
literal or a path, and `<..>` only after a path or `for`. Everything else
keeps `field_construction`: a construction (`Task { buffered: None }`), a
literal, closure, `|`, `.`, `as`, `?`, `..`, unary or binary operator, call
(`compute()`), macro `!`, nested brace, array element list (`[A, B]`, `[1, 2]`) or non-path length
(`[u8; N + 1]`, `[compute(); 3]`), a second field on the line, and an
initializer or discriminant `=`. Declared limit: a bare path such as `None` or
`Foo` is indistinguishable from a type, so `value: None,` inside an item macro
reads as a declaration; so does `A + B` between two bound names and a
parenthesised single path `(a)`.
A parameter line of a `fn` written in a macro call body (`feature! { fn f(
a: u32, ) {} }`) is a declaration under the same type-syntax allowlist
(#13983). Its `( .. )` tree must directly follow `fn name` or `fn name<..>`;
the generic list must balance, may hold `Item = u8` and `Fn() -> u8` bounds,
and fails closed on `;` or `=>`. The parameter list must sit in an item
position of the macro call: the call's own token tree, or below it only
`{ .. }` trees that are each an `impl`, `trait` or `mod` body or the body of a
nested `name! { .. }` call, at most eight levels deep. A fn-pointer type
(`fn(..)`), a call argument (`make(a: 1,)`), a macro arm, a struct literal and
a default value (`d: u32 = 1,`) keep their probes. Declared limits: a receiver
line (`&self,`) has no type and is not classified by this rule, and a fn nested
inside another fn body in a macro keeps `field_construction`.

A complete Rust item moved within its file and its owner, with no other
change, seeds no probe on either side (#15110). The removed run and the added
run must hold the same text and the same code once comments and strings are
blanked, no other run may hold that text, the block must be one or more
complete items starting at an item boundary, and both copies must sit in the
same owner: the file's top level, or the same chain of `mod` headers ending in
a `mod`, `impl` or `trait` header. An owner block that opens with an inner
attribute is never that owner. A file where order or source position is
observable keeps every move probed: `macro_rules!` or `#[macro_use]`,
`std::panic::Location`, `line` or `column` imported under another name, or a
macro invocation outside a short list of position-free standard macros. A
statement, field or variant reordered inside its parent, a move into another
owner, a fragment of an item and a move with an edit keep their probes.

A replaced line whose code is unchanged seeds no probe on either side when
the only difference is a trailing `//` comment, its line ending, or a block
comment inside the line (`if x > 1 /* old */ {`) added, removed or reworded
(#14175, #15232). For a block comment, each line is read on its own: its code
with comment and literal contents masked and whitespace kept only where it
separates two word characters or two characters of a longer Rust token
(`&&`, `==`, `::`), and the raw text of each string and character literal,
must equal the other line's. At least one side must hold an actual block
comment before any line comment.
These keep their probes:
- a comment that held two tokens apart (`a/*x*/b` against `ab`);
- a documentation comment (`///`, `//!`, `/**`, `/*!`) on either side;
- a line that ends inside a comment or string, or that reads differently in
  its file than alone (inside a multi-line comment or string);
- a changed literal;
- a position macro or string continuation on either line.

Finding IDs remain content-addressed by path, probe family, owner and normalized
expression. Line movement, checkout root, diff/discovery order and unrelated
files do not change those inputs. Formatting whitespace outside Rust literals
collapses; whitespace inside ordinary/raw string, byte, C-string and character
literals remains data. The terminator of an actual line comment remains one LF:
moving that boundary can change which tokens are active. CRLF, trailing comment
whitespace and following indentation normalize to that same boundary. Comment
text otherwise retains its existing contribution to source identity; this is
not comment elision or general semantic equivalence. A material change to an
identity input invalidates the
ID so an earlier suppression cannot silently select a different value. Genuine
repeated expressions retain distinct ordinal-suffixed IDs. The public-path
metamorphic and stale-suppression controls are in
`crates/ripr/tests/finding_identity_contract.rs` (#8832). Distinct expressions
that share an fp8 at one owner take their collision ordinals from a full
payload digest, so their IDs do not depend on diff order (#8838). The
sole-expression half of #8838, a lone changed expression whose fp8 equals a
different earlier expression's, remains unmet acceptance; duplicate-expression
ordinal tests do not establish collision stability or waive this requirement.

Each finding should carry:

- changed behavior
- probe family
- RIPR stage evidence
- related tests, if any
- oracle evidence, if any
- observed activation values, if statically visible
- local flow sink family when the changed behavior reaches an observable
  returned value, error variant, output field, match result, event/outbound
  call, state write, persistence write, log message, configuration change, or
  generic call effect
- missing discriminator
- recommended next step
- stop reason for unknowns

Exhaustive human Changed source fragments preserve the complete source and wrap
printable Unicode by display cells between extended grapheme clusters. The
fixed payload budget, oversized-cluster exception, ASCII/multiline compatibility
and literal consumer controls are specified by
`fixtures/rust_long_expression_display_bound/SPEC.md` (#7595).

## Inputs

- Rust/Cargo workspace root
- Git base or explicit unified diff
- analysis mode
- optional repository configuration

## Outputs

- human findings
- versioned JSON findings
- GitHub annotations
- LSP diagnostics and hover content when used through the editor
- agent context packet for a selected finding

For the same workspace, diff and root path, `ripr check --diff` stdout in the
pinned formats (`human`, `human-full`, `json`, `json-terse`, `agent`,
`github`, `sarif`, `missed-txt`) is byte-identical across repeated runs, a
cold or warm run cache, one or four analysis workers (`RAYON_NUM_THREADS`),
and the workspace's files written in reverse order. Not covered by this
contract: `check-findings-json`, whose artifact stamps a per-run time unless
`RIPR_GENERATED_AT=unix_ms:<millis>` pins it (the pinned artifact then
repeats byte for byte, and a malformed pin refuses the run), and
the human digest's one-time first-run legend (#10481), which is intended
state. Rerun commands carry the absolute root, so output also differs by
checkout location (#14230).

The same pin sets a receipt's `written_at` and the report commands'
`generated_at`, which are otherwise the only bytes that differ between two
writes of one receipt or report; a malformed pin refuses those commands
before anything is written (#14230). The pin never moves a deadline
judgment: `ripr zero status`, which judges review deadlines against its own
stamp, stays on the current time.

A patch ripr loads from Git (`--base`, the working tree, and the recorded
`pr.diff` of the PR-evidence and CI-packet captures) carries no text after a
hunk header's closing `@@`. Git fills that position from the path's diff
driver (a `diff=rust` attribute, a `diff.<driver>.xfuncname`), which differs
between machines and cannot be pinned from the command line, so
`input_identity` and the recorded bytes would otherwise follow personal Git
configuration. The ranges, the hunk bodies and every other line are kept as
Git wrote them. A `--diff` file is read as given (#14230).

The same patches hold a source file's text whatever Git would print for the
path. A `-diff` or `binary` attribute, or a diff driver marked `binary`,
makes Git print `Binary files ... differ` in place of hunks, and the
attribute can come from `.git/info/attributes`, `core.attributesFile` or the
system attributes file, none of which the repository carries. When a section
for a path in a language ripr routes comes back binary, the loader asks Git
for those paths again with `--text` and takes the text section in place of
the binary one. It takes the section only when it holds no NUL byte, so a
UTF-16 source file or a binary file with a source extension stays as Git
printed it and is disclosed as unread (RIPR-SPEC-0083). NUL is Git's own
test for binary content, applied to a blob's first 8000 bytes, so two
checkouts of one range load the same patch. One case is left: a NUL past
those bytes, on a line the patch shows, in a file under a binary attribute,
which Git alone prints as text and ripr leaves binary and disclosed. A
committed `.gitattributes` line is read through the same way: an
attribute does not take a text source file out of the analysis. A deleted
source file is read the same way, so its removed lines are in the patch on
both checkouts. Files in other languages and `--diff` input are untouched
(#14230).

## Classifications

Static findings may use only these exposure classes:

- `exposed`
- `weakly_exposed`
- `reachable_unrevealed`
- `no_static_path`
- `infection_unknown`
- `propagation_unknown`
- `static_unknown`

When one changed expression (same file, line and text) carries findings of more
than one class, the check summary reports `conflicting_expressions` with the
number of such expressions, emitted only when above zero. The per-class counts
still count every finding, and selecting a finding by location stays ambiguous
rather than picking a class (#11554).

`exposed` requires reach evidence that a test runs the changed owner: a
captured call, a helper chain, or assertion affinity. A test linked only by
sharing the changed file, module, or a name token stays listed as the likely
place to add a test, but reach is `weak` and the finding cannot be `exposed`.
When reach is built from proximity-only relations, the reach-stage summary's
look-text may name tests linked by same test file, same module, or
owner-named test, but must not name tests linked only by
`weak_token_substring`. When every related test is a name-token match, the
summary reads that tests share only a name token without listing names. That
filter applies only to the reach evidence summary; related-test rows and
other evidence paths may still name token-linked tests (#8387). One exception
applies in a diff run: a related test whose span contains a line the diff adds
or changes is named first in that look-text whatever links it, because the
author wrote it for this change. The reach state and confidence are unchanged.
In the related-test rows, when no row has an established relation (every row
is a same-file, same-module, owner-named or name-token link), such a
diff-touched test leads the whole list rather than only its own confidence
tier; confidences, credit and lists with any reach-bearing row are unchanged.
When a `weakly_exposed` finding has weak reach and every related row is a
canonical proximity relation, its next step asks the reader to inspect existing
tests, doctests and examples before changing assertions. Proximity does not
establish that an assertion is broad or that a test is missing. Exact-sink
advice suppression, assertion-shaped owner guidance and specific wrapper-error
limitations retain their existing precedence. This guidance does not index or
credit documentation examples, change classifications, or admit a repair.
For a predicate probe, `exposed` also requires one test that both feeds a
boundary input to the owner and holds a discriminating oracle on that call's
result; otherwise the finding is at most `weakly_exposed` and names
`same_test_pairing_missing` (#4828).
When the edit touches one comparison of a condition joined by `&&` or `||`, a
call pairs if the whole condition, evaluated at its arguments, answers
differently on the two versions (#21351). For `a > 0 && n > 50`, was `n >= 50`,
`f(1, 50)` pairs and `f(0, 50)` does not. A call does not pair when an outer
`if` or an earlier `if c { return x; }` keeps it from the condition, when
something that ripr does not evaluate may do so (a `?`, a loop, a match arm, a
macro), or when the whole owner is evaluated and returns one value on both
versions. A constant of the owner's file, such as `LIMIT`, is read as its
integer value (#21321).
For a field-construction probe whose every exact pin sits beside a pin of a
sibling field, bound to one operand of the changed initializer, at the same
value, the finding is at most `weakly_exposed` and names
`field_pinned_equal_to_operand` (#7077, RIPR-SPEC-0197 rule 7).

Each part is read as an integer when its operand stands for one (#21394): a
field of a record argument (`&Point { a: 1, n: 50 }`), the variant of an enum
argument compared with `Kind::Paid`, a `bool`, the `len()` or `is_empty()` of a
string or list, a string compared with a literal or asked for a literal prefix,
suffix or part (#21440), the `is_some()` or `is_none()` of an `Option`, and an
`f64` that is only compared, by its millionths (#21321). An argument
that does not spell the value, another method, arithmetic beside a field, and an
enum whose `PartialEq` the workspace writes by hand are not read. When the whole
owner is read too and returns the same value on both versions, the call does not
separate them, whichever branch it takes. When the owner is not read, the
branches of the changed `if` are: a call whose old branch returns the value that
its check expects separates the versions only when the new branch is known to
return another one, as `2` for `1` or `Err("no")` for `Ok(3)`. The check is an
`assert_eq!`, an `assert!(a == b)` or a guard `if a != b { return Err(..) }` in
the test itself, on the bare call or on the local that holds it. A branch that
computes an integer from the parameters (`n - 50`) is evaluated for the call. This
reading gives no answer, and the finding keeps the one it had, when the value of
the old branch is not read (`fee(n)`), when no such check is on the result
(`f(k, 50).min(1)`), or when the owner is a method and the workspace defines
another function of its name.

A condition over the elements of a list argument is judged at each element that
the call spells (#21446), and the answers are combined as the function does. The
function is one `iter()` chain that ends in `any`, `all`, `position` or
`filter(..).count()`, one that filters and collects into a `Vec`, or one loop
that adds one, pushes or returns a `bool` under that condition alone. Any other
body is not read this way. The last expression of a function that returns a
`bool` is judged as an `if` condition is (#21440).

A list that differs between the versions may still share its first element, or
be non-empty on both. So the function's result is worked out on both versions,
and the asserted operand that holds the call is evaluated on each: `vec![6]` and
`vec![6, 5]` differ for the whole list and for `.len()`, and agree for `[0]`,
`.is_empty()` and `.len().min(1)`. The call counts only where exactly one
operand holds it and that operand has a known value on each version, and not the
same one. When the loop pushes something other than the element itself, only the
length of the list is known. A sum, a further chain or a helper earns nothing.

An unguarded whole wildcard pattern (`assert!(matches!(value, _))` or
`assert_matches!(value, _)`) accepts every value. Its oracle is
`relational_check` / `weak`, so it cannot establish exact discrimination or
promote a finding to `exposed` (#5397). Exact patterns and wildcard patterns
with an explicit guard retain their existing classification. This bounded
rule does not solve general pattern exhaustiveness or compound conditions.

A standalone `matches!` invocation computes a boolean without failing the
test. Discarded expression statements and unconsumed bindings therefore
provide no assertion oracle, whether the pattern is wildcard, exact or
guarded (#5713). Parser, lexical and registered-harness admission share this
boundary. Actual asserting wrappers retain their existing classification;
an unrelated observer on the same line cannot acquire the discarded
matcher's pattern. The lexical extractor retains a recognized observer
within its scrutinee, such as smoke credit for `result.unwrap()`.
The dedicated terminal Result-guard scanner still recognizes matchers that
participate in its failure decision. This rule does not infer boolean
dataflow across bindings.
Lexical projection is bounded to 16 nested matcher/block steps and omits
oracle credit on exhaustion; parser-rejected deep source cannot recreate an
unbounded recursive fallback.

A setup statement that only unwraps a value (`let d = f().unwrap();`) is not
the test's oracle. When the same test also has an asserting row, the bare
`unwrap`/`expect` row is not listed beside it, whether the statement is written
on one line or as a multi-line method chain whose continuation lines each begin
with `.` (a builder chain, #9122). Fail-closed: the row is dropped only
beside another matched oracle, so a test whose sole oracle is the unwrap stays
listed as smoke, and a chain that ends in another call, contains an assertion,
or is several statements stays listed. The remaining row keeps its own
assertion-kind grade; nothing is promoted.
Unrecognized compound computations with a surviving matcher and no supported
asserting wrapper receive no oracle credit. Existing terminal Err-return and
guarded Result failure authorities retain consumed matcher evidence.

## Non-Goals

This spec does not require:

- running mutants
- proving adequacy
- generating complete tests
- whole-workspace semantic proof
- coverage reporting

## Acceptance Examples

Boundary example:

```rust
if amount >= discount_threshold {
    apply_discount(...)
}
```

If existing tests use `50` and `10_000`, and only assert
`quote.total > Money::zero()`, `ripr` should report weak exposure and name the
missing equality-boundary value and exact assertion shape.

Returned-comparison boundary example:

```rust
pub fn ships_free(items: u32) -> bool {
    items >= 10
}
```

When the changed comparison is the whole tail expression of an owner with a
return type (no `;`, `if`, `let`, `return`, or continuation line; comments are
ignored when matching the line), its boolean is the returned value, so the
predicate propagates to the returned value without a branch. If tests reach the owner, directly or through a wrapper such
as `shipping(items)`, only at `20` and `2` items, `ripr` should report weak
exposure naming `items == 10` with the boundary-test next step, not
`propagation_unknown`. A predicate retargeted from a changed `let` initializer
keeps its RIPR-SPEC-0158 operand-value limitation and does not gain this sink.

Error example:

```rust
Err(Error::InvalidCurrency)
```

If a related test only checks `result.is_err()`, `ripr` should distinguish that
from an exact variant assertion.

Side-effect example:

```rust
events.publish(DiscountApplied { amount })
```

`ripr` should report the propagation sink as an event or outbound call rather
than a generic call effect. Similar syntax-first labels should be available for
state writes, persistence writes, log messages, and configuration changes. When
the sink family is not statically obvious, `ripr` should keep the older
`call_effect` fallback or report propagation as unknown with a stop reason.

Field-assignment boundary example:

```rust
let mut file = File::default();
file.body_model_version = HIR_BODY_MODEL_VERSION - 1;
load(&file);
```

For a predicate comparing `file.body_model_version == HIR_BODY_MODEL_VERSION`,
RIPR may credit the direct field assignment as activation evidence only when
the object, field, same-file literal constant, bounded `+/-` integer offset,
and source order are exact and unambiguous. The equality value and its adjacent
integer boundaries must remain distinct. Other objects, other fields,
similarly named constants, helper-only assignments, and opaque right-hand
expressions must not be credited. Assignments nested under control flow are not
unconditional evidence, and an intervening explicit mutable borrow invalidates
an earlier field value. An otherwise related test with an unsupported or
invalidated direct field assignment must stop as
`field_assignment_value_unresolved` instead of receiving a repair
recommendation that the analyzer cannot credit.

Parameter-field assignment against a named constant (#6671):

```rust
pub const CURRENT: u32 = 7;
pub fn is_stale(manifest: &Manifest) -> bool {
    CURRENT > manifest.version
}

// related test
let mut manifest = Manifest::default();
manifest.version = 7;
is_stale(&manifest);
```

When the changed comparison reads a parameter field against a same-file
boundary, RIPR credits a direct field assignment in a related test only
under these conditions:

- **Admission:** the assignment is on the same local object expression
  passed in the parameter slot of a resolved owner call, so
  `is_stale(&manifest)` may read `manifest.version` assigned on that
  `manifest`.
- **Invalidation:** the owner writes to that field, or shadows or
  reassigns the base parameter, on or before the predicate line; the
  caller's field value no longer reaches the comparison.
- **Identity:** a right-hand side that names the boundary constant counts
  only when the constant is declared once in the owner file and the test
  file does not declare a same-named constant; a spelled literal is
  judged on its own value, without naming the constant.
- **Operand order:** reversed comparisons (`CURRENT > manifest.version`
  and `manifest.version < CURRENT`) orient the owner-bound field as the
  tested input and credit the same assignments.

Boundary-literal infection example:

```rust
// changed owner
if weight_grams > 2_000 { 400 } else { 150 }

// related test
assert_eq!(fragile_fee(parcel_weight("crate")), 400);
assert_eq!(tax_bps("EU"), 2000);
```

A literal that matches the changed boundary counts as infection evidence only
when it flows into the changed owner's inputs: an argument of a direct call to
the owner, a number or boolean bound by the test's single immutable
`let name = <literal>;` declaration and passed to the owner (read through the
shared let-binding scan in `analysis/value_resolution.rs`), a table-row cell,
or a builder-method argument. The activation authority
(`analysis/classify/activation.rs`) separates these inputs from assertion
arguments, and the infection stage reads that separation instead of scanning
every literal in the test. An assertion's expected value (the `2000` above) is
an oracle, not an input, so it must not produce `infection yes`; RIPR reports
`infection weak` and says the boundary literal appears only outside the
owner's inputs. A `mut`, shadowed, string, or computed binding is not an
exact input value.

A changed comparison with a character (`digit > b'9'` to `digit >= b'9'`) often
reads one character of a text parameter. RIPR traces the compared operand back
through the owner's body to a `&str`, `&[u8]`, `String` or `Vec<u8>` parameter.
When a call that a real assertion checks passes that parameter a text literal
that holds every changed character where the comparison can read it
(`digits("192a")`), RIPR reports `infection unknown`, names the text, and says
that it does not follow which characters reach the comparison (#5305). It then
reports neither "no detected boundary input" nor a missing value for that
comparison, because the test may already pass it, so a finding that read as a
gap for that reason alone reads `infection_unknown`. The text never earns
`infection yes`: the loop may stop before the character. The reading does not
apply, and the finding stays as it was, when:

- the operand reaches the comparison another way: from another parameter, a
  field, a helper call, `len()`, `map`, or arithmetic;
- the owner may change the text or the character in place on the way
  (`b.reverse()`, `b[0] = x`, a macro that names it);
- the comparison reads one fixed place (`b[0]`, `chars().next()`) and the text
  holds something else there, or RIPR cannot tell which place it reads
  (`b[k]`, `rest[0]` on a cursor, a slice such as `s[1..]`, `skip`, `take`).
  A cursor that a loop moves on (`rest = &rest[1..]`) and `first()` or another
  loop reads may stand at every place;
- the call changes the text first (`"192a".replace('9', "8")`), or the text is
  only a table cell, a comment, a message or an expected value;
- no assertion checks that call, or the test is `#[ignore]`d, since that is
  the clearer gap;
- a condition was removed, or another changed condition compares with something
  other than a character.

Every readable direct free-owner call contributes its own input row, including
repeated or nested calls on one source line (#13373). The source line shared by
call facts is a location, not a limit of one input. A nested call's input is
separate from its result: reading the inner literal does not evaluate the outer
call argument. Same-named methods, sibling owners, shadowed names, strings and
comments cannot supply the changed free owner's input; unresolved identity keeps
the existing conservative reading. A changed method reads the further calls of a
line only on the receiver of the first one (`(l.over(50), l.over(10))`, #22962).
A receiver that is no plain variable or field, or that the line binds again,
leaves the first call as the only input. So does a further call whose result is
only stored (`let _b = l.over(10);`): nothing shows that a test looks at it.
On a multi-call owner line, boundary pairing selects the call occurrence
whose return is actually observed. It does not borrow an inner call from a call
argument, arithmetic, a message or an unsupported wrapper/operator. A readable
inner input remains evidence; a missing observer association is not a missing
boundary input. An independently observed direct boundary call retains credit.
A record literal passed to an owner that reads its parameter only as
`param.field` feeds the owner only the fields it reads (#17961). In
`adult(&P { age: 40, score: 18 })` with owner `p.age > 18`, the `18` sits on
`score`, which `adult` never reads, so it is no boundary input and the value
finding reads at most `weakly_exposed`. A boundary literal on the read field
(`P { age: 18, .. }`) keeps its credit. An owner that uses the parameter any
other way (passes it on, or names it inside a macro) keeps the whole literal as
its input, the existing reading.

An edit that adds or removes a `&&` or `||` operand (`other > 0 && 100 <=
points` to `100 < points`, in an `if` or a match guard) changes more than the
surviving comparison. An input at that comparison's boundary says nothing
about the operand that came or went, so the predicate reads `infection
unknown` and names the old predicate (#7898). The rule compares the masked
sequence of `&&`/`||` connectives in the probe's old and new text (a `||`
that opens an empty closure, as in `unwrap_or_else(|| 0)`, is not one), the
same reading the guard-only arm filter uses. It replaces only boundary
credit: an unresolved boundary keeps its own reason, and a predicate with no
input at its boundary keeps its weak reading. An edit inside one operand of
an unchanged chain keeps its boundary credit. Because it compares only the
connectives, swapping one operand for another (`a && 100 <= p` to `100 < p
&& b`) or regrouping a chain is not yet caught. A chain that rustfmt split
across removed lines (`if other > 0` over `&& 100 <= points`) is read whole
(#7945): when a predicate's replacement block removes two or more consecutive
old lines and one of them starts or ends with `&&` or `||` outside strings
and comments, the predicate's old text is the whole block, joined into its
one-line spelling, instead of the one removed line that pairing names. A
block holding a comment keeps its line breaks and is compared uncut. A block
holding more than one statement head (outside strings and comments it holds
a `;`, a `}` or more than one `{`) is not read whole, because its connectives
belong to several predicates; it keeps the single-line pairing, and its
lines keep their own probes. The chain's old lines
(each line that starts or ends with a connective, and the neighbour it
continues) are the predicate's old side, so they get no deleted-line probe of
their own: one operand of the old chain is not a predicate an input at its
boundary can expose. A new-side chain that spans several added lines still
reads its probe's own shape text.

A computed argument or operand is not the literal it contains. An owner-call,
table-row, or builder-method argument that applies a binary arithmetic,
bitwise, or shift operator (`order_discount(base + 1)`, `.amount(base + 10)`,
`1 << 4`, `16usize - 1`; a sign is a float exponent only directly after the
`e`/`E` of a decimal mantissa such as `1e-5`; an operand may end in a call,
index, block or `?`, as in `name.len() + 10`, `{ x } + 1` or `parse(s)? - 1`)
or repeats an array element (`&[b'f'; 16]`, whose `16` is a length) yields no
input value. A table-row or builder line is split at top-level commas with
full `()`/`[]`/`{}` depth, and a char or byte literal such as `','` or `b'('`
is one value, never a delimiter, so `(',', true)` passes `','`. An escaped
char literal (`'\n'`, `'\x41'`, `'\u{2C}'`) closes where the shared
char-literal reader closes it and is exactly one value: no digit inside the
escape is read as an input (#17997). A line holding `[(` is a table row only
when nothing computes around that array: `normalize(&[(10, true)])` hands its
rows to a lowercase call, so its `10` is not a row, while `for (n, ok) in
[(10, true)]`, `vec![(10, true)]`, `Some([(10, true)])` and a std collection
constructor (`HashMap::from([(10, true)])`) stay rows. A row array beneath an
opaque call (`check_all(&[(2, true)])`, or the multi-line `check_all(&[` form)
is neither credited nor dropped silently: when no owner input matches the
boundary the changed boundary is unresolved, not a weak gap, because the call
may forward the rows to the owner. A line with one dirty `[(` is rejected as a
whole, and the abstain is conservative: a test whose rows truly miss the
boundary also reads unresolved. A callee spelled with non-ASCII identifier
characters (`café(10)`) is a call like any other. A builder call whose argument list is still open at the end of a line
(`.amount(base` then `+ 10)`) is not read line by line: it leaves the changed
boundary unresolved, not a weak gap, under the same condition as a deep line.
That condition also holds when the owner is passed as a path
(`rows.into_iter().all(score)`), whose rows no call argument shows. A nested
continuation (`.amount(helper(` then `10))`) is a known limit: the line-at-a-time reader does not detect it. Below
the line itself, only a constructor or variant whose last path segment is
UpperCamel (`Some(10)`, `Token::Num(5)`, `Case { n: 1 }`), `vec![..]`, or a
bare tuple or array passes its contents through; a method call
(`x.min(10)`, `10.min(x)`), a lowercase function or macro call, an index, or
a block computes its argument. A table-row or builder line nested deeper than
32 levels is not read. It leaves the changed boundary unresolved only when its
test also calls the owner (or the helper chain's entry) with an argument that
is not an exact value, and only after the exact owner calls show no boundary
input, so a deep row feeding something else hides neither a credited
`score(10)` nor a missing input beside `score(20)`. When the owner is called
but every call passes only computed arguments, a compared operand that is
neither a parameter, a literal, nor a constant (a local counter `count`) is
unresolved, so a stray test literal such as an array length never reads as a
weak gap. A comparison
operand that computes its value (`CURRENT - 2 > version`, `s.len() < 2 + 2`)
contributes no boundary literal, so `CURRENT - 2` is never read as the
boundary `2`. Nor does the index of a tuple field: `n > pair.1` is not a
comparison with `1` (#20424). A compound condition
(`&&`, `||`) is read one top-level comparison at a time, so a literal inside a
computed operand of one comparison is not the boundary of the whole condition.

Unresolved boundary input example:

```rust
let mut count = 0;
for _ in hex {
    count += 1;
    if 16 < count { return Err(TooLong); }
}
```

An input RIPR cannot read is not a missing input. When a changed comparison's
operand is neither a parameter, a value the bounded evaluator folds from a
related test's exact inputs, a literal, nor a named constant (a local
accumulator such as `count`, `s.len()`, `name.split_whitespace().count()`),
including when neither operand is readable (`out.len() != data.len() / 2`), or
when a related test feeds the compared parameter a computed argument, directly
or through a resolved helper hop whose call-site argument is computed
(`score(y + 1)`), no input row says which side of the boundary a test reaches.
A computed argument counts only when it is one definite value: its variables
are all bound to exact values or constants (`base + 1` with `let base = 9;`,
`[b'f'; 16]`), or, at a hop, to the caller's parameters under exact entry
rows. A computation over a value RIPR cannot bind (the loop variable in
`can_retire(age + 1)`) is no more readable than that bare variable, which
yields no input row without unresolving the boundary. RIPR does not name a
missing equality discriminator for it; `ripr check` reports `infection
unknown` with `Changed boundary input is unresolved` and the operand or
parameter it could not read. A test input literal that merely equals a
literal in the comparison does not credit such a boundary; only an exact
observed equality does. Exact inputs that all sit off the boundary keep
the missing equality discriminator.

A second bounded source for the same family is direct literal slice arguments:
every related test calls the owner only inside its standard assertion macros,
straight-line, with a literal `&[..]` at the measured parameter (array-repeat
forms excluded). The call result must reach the assertion unchanged, as the
whole compared operand or one side of a top-level comparison; arithmetic,
branches, short-circuit operands, message arguments, bound or computed inputs,
early returns and any extra owner reference leave the input set unresolved. The
literal's length is its element count, the call's source and line are the
witness, and the table gates above (unique free owner, eager path, admitted
assertion context) still apply. In this direct-call form the argument
may also be exactly `&Vec::new()` or `&vec![]`, length zero (#6501). No indexed
file may then declare a name `Vec`, or a macro named `vec`, respectively.
Capacity, repeat or non-empty constructors, qualified or generic paths, `&mut`
borrows and bound values are not read as empty.

One bounded cardinality family reads a direct immutable slice parameter's
`.len()` compared with a plain decimal integer. Every reach-bearing related
test must make one binding-resolved ordinary owner call through an eager,
nonempty immutable constant-row table. Each argument row must be an immutable
reference to a literal array, and the complete index must contain no non-test
caller of the owner. Tables have at most 64 rows and 256 scalar literal
elements per slice (4 KiB source per slice). Cardinality comes from the array
shape, never its elements or neighboring assertions: `[0, 0]` has length two.
The existing assertion-context authority must admit the table's assertion
macros. Equality keeps the matching call's source and line; otherwise all
observed lengths support the missing equality. Computed rows, extra calls,
helper or alias reach, opaque macros, mutable or shadowed bindings, skipped
loops, asynchronous owners and custom `.len()` receivers remain outside this
family. Other ordinary calls, method calls, closure invocation, suspension and
yielding, explicit `loop` and `while` constructs remain outside the family. Standard assertion operands are parsed too:
only the direct immutable result binding and intrinsic `iter().min()` /
`iter().max()` observations rooted at the exact
immutable slice column are admitted. Their `unwrap()` requires every row to be
nonempty; `unwrap_or(&literal)` also admits empty slices. Same-named methods on
other receivers and unresolved calls inside assertion operands are refused.
Owners must be nongeneric with a primitive scalar result. User-defined types,
traits, implementations, type aliases and imports other than `use super::*`
in the indexed files withhold this family; it does not resolve operator dispatch
or primitive-name aliases. Other assertion value paths and local operand
bindings remain unsupported.
A try expression anywhere in the test function withholds this producer:
a discarded fallible closure can exit before the call or skip later rows, and
this family does not resolve that control flow. The refusal also applies when
no assertion invokes the independent assertion-context authority. Every source
use of the owner's identifier must be accounted for by its declaration and the
admitted direct calls; recursion, function pointers, explicit imports and opaque
uses withhold this bounded producer. Documentation
references, explicit `doc` attributes, documentation code blocks, workspace
macro expansion, possible standard-macro rebinding and attributes other than
ordinary test and `cfg(test)` withhold this producer too. Plain documentation
comments remain eligible subject to reference accounting. It reuses
existing unseen-reach, macro operand and binding authorities only as refusals;
it does not resolve expansion or award evidence from it. Unreadable
inputs never disappear from an absence claim (#7553). This producer records
activation, while existing oracle and same-test pairing gates retain their
limitations; it does not independently qualify strong direct-table exposure.
This does not evaluate buffer arithmetic or similarity algorithms and does
not change classification precedence or unresolved macro/dispatch authority.

The human report's "Why unknown" line for `infection_unknown` says the change
"reaches a sink" only when the propagation stage is `yes`; otherwise it says
no sink the change reaches was established.

Radix-prefixed literal rule: a test argument or boundary operand written as a
radix-prefixed integer (`0xFF`, `0XFF`, `0b1010`, `0o17`, optionally with a
leading `-`, `_` separators, and a trailing type suffix that ends the literal)
is read as one value spelled as written, never as its leading `0`. A literal
input equals a boundary only when both spell the same literal, so `0x10`
against a `0xFF` boundary is off the boundary (`weakly_exposed`), `0xFF`
against `0xFF` stays at it, and a hex input is not credited against the
decimal spelling `255`, the safe direction already taken for `1_000` versus
`1000`. A radix marker with no valid digit after it (`0x`, `0xg`, `0b2`, `0o8`)
keeps the earlier reading.

Named-constant boundary example:

```rust
pub const DISCOUNT_THRESHOLD: u64 = 10_000;

if amount >= DISCOUNT_THRESHOLD { /* discount */ }
```

When a changed comparison's boundary operand names a constant (an upper-case
identifier, optionally `Self::` qualified), RIPR looks the constant up in the
owner's own source file through the shared named-constant lookup in
`analysis/value_resolution.rs`, for both `ripr check` and repo-seam grip:

- a constant declared exactly once as an integer literal resolves to that
  value, so a related test input equal to it (`discounted_total(10_000)`)
  observes the equality boundary;
- the declaration counts only where the changed function reads it (#20577):
  an item of its own module or of its body, or an item of another module of the
  same file that it imports by one plain path (`use m::NAME;`,
  `use super::NAME;`, `use crate::m::NAME;`) or, without a named import, by a
  glob of that module. A `use` among the function's own statements counts
  before the module's. `crate::` is followed in `src/lib.rs` and `src/main.rs`
  only. `Self::NAME` is read from the function's own `impl` or
  from an inherent `impl` of the same type. Any other declaration of the name
  (another module, a trait's default) leaves the boundary unresolved, because
  the function may import a different constant of that name;
- a test argument that names the constant itself
  (`discounted_total(DISCOUNT_THRESHOLD)`, `pricing::DISCOUNT_THRESHOLD`)
  observes the boundary by identity when the owner's file declares that
  constant exactly once, even when its initializer is computed. A test whose
  own file (other than the owner's) declares a constant of the same name, or
  whose file source is unavailable, is not credited by identity, because its
  argument may name its own constant;
- declarations are counted after any same-line `#[...]` attributes, so
  `#[cfg(a)] const LIMIT: u32 = 10;` beside a second `LIMIT` makes the lookup
  ambiguous rather than resolving to the unattributed one;
- a constant offset by an integer literal (`CURRENT - 2`, `LIMIT + 1`)
  resolves to the constant's value plus the offset when the constant itself
  resolves (`const CURRENT: u32 = 7;` makes `CURRENT - 2` the boundary `5`);
  the offset literal alone is never the boundary, and a test argument naming
  the constant is not the offset boundary by identity; when the constant's
  value is not a plain decimal literal (`10u32`, `0x10`, a computed
  initializer), the offset boundary is unresolved (`infection unknown`), not a
  missing input;
- a constant declared once with a computed or suffixed initializer keeps the
  missing equality-boundary discriminator, and its reason says RIPR cannot see
  the constant's value and that passing the constant itself is recognized;
- a constant the owner's file does not declare (imported) or declares more
  than once is not named as a missing discriminator, because no test could
  satisfy it. `ripr check` reports `infection unknown` and says it cannot see
  the constant's value; repo-seam grip reports activation unknown with the
  boundary-constant limitation and no actionable repair packet.

Appended string-equality arm example (#14388):

```rust
pub fn options_from_flag(flag: &str) -> Options {
    Options { retries: 3, verbose: flag == "-v" || flag == "--verbose" }
}
```

When the diff appends one `|| param == "lit"` arm to a chain of string
equalities on the same parameter (base `flag == "-v"`), a related test that
calls the owner with exactly the new literal (`options_from_flag("--verbose")`)
reads infection `yes` (medium confidence): distinct literals make every
original arm false on that input and the new arm true. The reading is
fail-closed and every other shape keeps the ordinary reading. It requires:

- every arm to be a plain `==` between the one parameter and an escape-free
  string literal, joined only by `||`, with distinct literals and the base
  chain equal to the head chain minus its last arm;
- the parameter to be declared `&str`, `&'a str`, `String` or `&String`
  (another type may implement `PartialEq<&str>` differently), never
  rebound, and the owner to have no other callers;
- an owner-call argument fact binding the parameter to exactly the new
  literal, and no assertion macro name rebound anywhere in the indexed
  workspace, since a rebound macro could discard the call. This is a
  workspace-wide condition, as in RIPR-SPEC-0353;
- the chain to be the owner's first decision and to end its expression. No
  `if`, `match`, loop, `return`, `break`, `continue`, `?`, `=>`, closure,
  `&&`, macro, call, index, `/` or `%` precedes it, and `,`, `;` or `}`
  follows it.

Integer and char arms read the same way (#15027): `n == 1 || n == 2` with
`n` declared as a primitive integer (`u8` to `u128`, `usize`, `i8` to
`i128`, `isize`), and `c == ',' || c == ';'` with `c: char`. Every arm
uses one literal kind. Integer literals are plain decimal, with no sign,
suffix, underscore, radix prefix or leading zero, and at most 18 digits, so
two distinct spellings are two distinct values (`5` and `05`, `5_u32` or
`0x5` decline). A longer literal declines too, which costs only recall. A char
literal is one unescaped character that cannot read as an operator, so
`'|'`, `'!'`, `'('` and any escape decline. A newtype, a float, a reference
or a `u8` compared with a char literal declines. The infection summary names
the kind: "every original integer-equality arm is false".

When such a chain (string, integer or char) is the owner's returned tail on
the changed line, propagation reads `yes` through the return sink. Any input
equal to the new literal flips the whole chain, so the chain's change is the
returned change. Any other `||` or `&&` tail keeps no sink, because a changed
operand of `x > 1 || y` may be masked by `y`. The sink establishes
propagation only. A test that passes only an original arm's literal still
leaves infection short of `yes`.

Entered inserted guard with a constant bound (#20535): a pure insertion
whose line is `if <parameter> <op> <CONSTANT>` (in a diff, and every such
line of a whole-tree check) can take the inserted-guard reading (#12414),
which needs the constant's integer value from the owner's file to say
whether a test input enters the guard. When that reading finds a related
test input that enters the guard, it names no missing input, and the
constant bound had no reading of its own. Infection is then `weak` ("Related
tests pass `<parameter>` the values [...], and none is the changed boundary
<CONSTANT> [<value>]") only when all of these hold for every related test:

- the test calls nothing but the owner (a name followed by `(` or a
  turbofish, other than the test's own declaration) and uses no macro but
  `assert!`, `assert_eq!` and `assert_ne!`;
- every mention of the owner in it is a direct call that passes the guarded
  parameter an integer literal of its type, or a name the test binds once to
  one and uses nowhere else;
- none of those values is the constant's value.

Otherwise this rule does not apply and the earlier reading stands, which is
`unknown` when no other rule speaks: a constant with no single readable
value (another file, two declarations), or a related test that calls a
helper, a wrapper macro or a constructor, or passes a test constant, a
fixture or a computed argument. Only the guarded parameter's argument is
compared, so the constant's value passed as another parameter does not count
as a boundary input. Two limits are shared with the literal spelling and are
not changed here: a test that is not a related test of the owner (one that
reaches it only through a helper, a wrapper macro, a function value or a
property-test macro) is not read at all, and when the inserted-guard reading
meets a related test it cannot read before one that enters the guard, it
leaves the guard to the boundary reading above, which may name the equality
input as missing.

Guarded boundary rule (#13037): a changed comparison joined by top-level
`&&` to guards that are each a bare owner parameter or its negation
(`order_cents >= FREE_OVER_CENTS && !express`) compares the parameter with
the boundary; the guards are not part of either operand. The boundary must
be a literal or a constant the rules above resolve, the compared parameter
and every guard must be parameters the owner never rebinds, nothing
before the changed line may divert a row, and the edit must leave the
guards as they were (same names and polarity): an edit that adds, removes
or flips a guard is not read this way, since rows that hold the new guards
may behave the same on both sides, and keeps the general reading. Every
related row must spell each guard as a literal. A shape with unchanged bare
parameter guards that misses another condition is declined, as listed
below. Then:

- only a test call that holds every guard as a literal (`express = false`)
  and sits on the boundary value activates the boundary, and same-test
  pairing reads each observed call (and each bound result) on its own, so a
  boundary call that misses a guard never pairs with an exact assertion;
- a boundary row tells the versions apart only when the edit changed just
  the operator and the old and new operators disagree at equality (`>` to
  `>=`, not `>=` to `<=`), or when an equality test (`==` or `!=`) kept its
  operator and changed only the compared value (`x == 4000` to
  `x == 5000`), whose new-value row takes the other branch in each version;
  a moved ordering threshold (`x >= 5` to `x >= 6`) is not read this way;
- a pure insertion is read only for a non-strict operator (`>=`, `<=`,
  `==`), whose boundary row enters the inserted branch, as for a lone
  inserted guard (#12414);
- when readable rows exist but none holding the guards sits on the
  boundary, the boundary is unresolved (`infection unknown`) with the guard
  and boundary value named. It is never reported as an actionable missing
  discriminator, because this narrow reading cannot tell a fixture or
  builder input it does not see from a missing one;
- a guarded shape this rule declines is unresolved (`infection unknown`)
  with the guards named, never an actionable gap. That covers a `mut` or
  rebound guard, a compared side that is not a plain owner parameter (a
  field, a local, a call or arithmetic), a boundary whose value the owner's
  file does not show, an earlier branch or early return before the changed
  line, a moved ordering threshold, operators that agree at the boundary, a
  strict inserted comparison, and rows that do not spell each guard as a
  literal. It does not fall
  through to the compound-predicate reading (#9637, RIPR-SPEC-0158), which
  reads the comparison without its guards and would credit a boundary row
  with `express = true`, a row neither version tells apart;
- when a conjunction includes an unreadable guard such as `ready()`,
  the caller's arguments cannot establish activation;
- a condition joined by top-level `||` only (`member || price >= 100`,
  #20206) keeps the reading it had, with one withholding rule on top. The
  comparison decides the result only when every other operand is false, so
  a boundary call that makes another operand true takes the branch on both
  versions. When some call passes the boundary value and no call of the owner
  makes the comparison decide, the boundary is unresolved
  (`infection unknown`) with the guards named. When the related tests
  lack the boundary value, the missing boundary test is reported as before,
  whatever a comment or production code passes. The
  rule acts only on what it reads in full: the changed line is
  `if <operands> {`, the owner's first decision, in a function without
  `self`; every other operand is a plain parameter or its negation that the
  body does not mention earlier; the comparison is between a parameter and a
  plain decimal number; the edit moved only the operator between the strict
  and the inclusive form of one direction; and every mention of the owner's
  name in the workspace is its one definition, a plain `use`, or a call that
  gives each guard as `true` or `false` and the compared argument as a
  plain decimal number, with nothing in the argument list but names,
  numbers and commas, and the compared literal fitting the parameter's
  integer type. A call gives a value by spelling it, or by a plain name that
  one immutable `let` in the function holding the call binds to that literal
  (directly or through plain `let` copies). Apart from those copies the
  function may use the name only as arguments of that one call. Neither its
  body nor the owner's may spell `fn`, `mod`, `impl`, `trait`, `const`,
  `static` or `use`, because an item or an import there may shadow the name.
  Outside comments and strings neither body may hold a non-ASCII character,
  because Rust can read two spellings of such a name as one.
  For the same reason the owner's code before the condition must be ASCII
  whichever way a call gives its values.
  The rule runs only on a complete workspace index, and an
  indexed file that spells `include`, carries a `path` attribute, declares
  a `mod` whose file is not indexed beside it, or defines a macro beside a
  mention of the owner also stops it, because a call may sit where the
  index does not reach. Any other shape, a single call it cannot read, or a
  call that does hold every guard on the boundary leaves the reading as it
  was, so the rule never adds credit and never touches a call it has not
  read. The whole-repo seam reading that `ripr repair` and the repo
  views use applies the same rule to the comparison's own seam (#20231): a
  seam has no old operator, so either direction of the boundary is read,
  and a boundary row that another operand decides no longer counts as a
  test that notices the boundary there either. It acts only when a related
  test call passes the boundary value; a suite with no such call keeps its
  missing boundary value. Like every reading, it sees only indexed files: a test target in a
  file the workspace walk leaves out (a generated file, a configured
  exclusion, an ignored directory such as `tests/fixtures/`, a symlink, a
  path outside the packages) is not seen, nor is a macro defined in another
  file that rewrites the arguments of a call spelled inside its invocation
  or declares an item shadowing a `let` or a parameter, and a second hunk that
  changes the same function is judged by its own finding;
- an edit that changes a guard beside the comparison (`!flag && price > 100`
  to `flag && price >= 100`, #20206) is read by the same rule for operands
  all joined by `||` or all joined by `&&`. The whole old and the whole new
  condition are evaluated for every call. When the related tests carry the
  boundary value and both conditions give every call the same result, the
  boundary is unresolved (`infection unknown`) with both conditions named.
  The joiner and the compared operands must be the same on both versions, and
  the line must be the owner's only change, because another edit may have
  moved what the guard means. The owner's body may spell none of the item
  or import keywords listed above, nor a non-ASCII character. A call that gets a different result, or
  that the rule cannot read, leaves the reading as it was;
- other compound shapes, such as `&&` mixed with `||`, two comparisons, and
  an edit that swaps `&&` for `||`, retain their existing reading.

Fixture `fixtures/rust_guarded_boundary_guard_missing` and honesty-corpus
case `rust_guarded_boundary_guard_missing_not_promoted` pin the guard-missing
boundary row as `infection_unknown`.

The repo-wide seam view (`--format repo-exposure-json`, the evidence `ripr
repair` reads) applies the same rule to the comparison seam it splits from
such a predicate (#14872). The seam's activation is `unknown` with the guards
named, and it carries no missing value, unless one related test call sits on
the boundary value while holding every guard, and a discriminating
assertion's compared operands observe that same call (the call, or `r`
from `let r = call;` with `r` bound once, as a whole operand; a line
with two owner calls, a call buried in a larger expression, or a name only
in the assertion message or a comment, does not count).
A literal, a test local bound once and never shadowed or reassigned, or
the boundary constant's own name each count; any other local, a `mut` or
rebound guard parameter, or a compared side that is not a plain parameter,
counts as unheld. A constant on the left (`LIMIT <= amount`) is oriented as
`check` orients it. The call must resolve to the changed owner, not a
same-named function in another module, and the seam keeps `unknown` without
crediting any row when the tested parameter may be rebound before the
comparison or an earlier decision in the owner can return first, the same
reachability `check` requires. Such a seam is not offered as a `ripr repair`
start (a `stock > 0 && blocked` change tested only with `blocked = false`
starts the whole-line seam, not the boundary). So a row that misses a guard can no longer grip the seam
while `check` reads the same change as unclear. Both views read the guard
from a conditional head, a simple let initializer, or a return expression.
Continuation lines beginning with `&&` belong to that predicate through
its opening brace or terminating semicolon. Comments do not supply a guard.
A comparison edit whose old line cannot be read with the wrapped guards is
declined. Honesty-corpus case
`rust_repo_exposure_guarded_boundary_guard_missing_not_promoted` pins the
conditional form. `rust_repo_exposure_guarded_statement_boundaries` pins
missed guards in single-line and wrapped let statements alongside an asserted
return with its guard held.

## Test Mapping

Output determinism (#14230):

- `crates/ripr/tests/output_determinism.rs::rust_check_output_is_byte_identical_across_runs_workers_and_write_order`
- `crates/ripr/tests/output_determinism.rs::python_check_output_is_byte_identical_across_runs_workers_and_write_order`
- `crates/ripr/tests/output_determinism.rs::typescript_check_output_is_byte_identical_across_runs_workers_and_write_order`

Fixture coverage:

- `crates/ripr/tests/whole_tree_constant_boundary.rs` (entered inserted
  guard with a constant bound: weak and baselined like the literal; an input
  on the value is not weak; an unreadable constant and a boundary input in a
  form ripr does not read stay unknown; only the guarded parameter is
  compared; the diff route names the same gap)

- `crates/ripr/tests/guarded_boundary_13037.rs` (guarded boundary rule: a
  guard-holding boundary pin is exposed; guard-missing rows, no boundary
  row, split tests, a guard-missing bound result (also beside a same-line
  sibling), an added guard, a moved threshold, operators that agree at the
  boundary, a strict insertion and a rebound guard are not credited)

- `unindexed_doc_assertion_prompts_inspection_without_credit_or_gap_claim`
- `weak_direct_owner_assertion_keeps_exact_value_advice`
- `wrapper_error_retains_specific_guidance_for_proximity_reach`
- `assertion_helper_retains_oracle_inspection_guidance`
- `fixtures/boundary_gap` (baseline)
- `fixtures/weak_error_oracle` (baseline)
- `fixtures/smoke_assertion_only`
- `fixtures/no_static_path`
- `discarded_matches_are_not_lexical_oracles`
- `deeply_nested_discarded_matchers_fail_closed`
- `discarded_matchers_cannot_supply_an_unrelated_observers_pattern`
- `repeated_matcher_text_in_type_trivia_cannot_move_the_observer`
- `discarded_matches_in_a_parsed_owner_test_are_not_oracles`
- `registered_trials_do_not_credit_discarded_matcher_computations`
- `asserting_wrappers_keep_consumed_pattern_oracles`
- `consumed_matcher_failure_guards_keep_their_result_oracle`
- `consumed_matcher_err_return_guard_keeps_its_exact_oracle`
- `asserted_bound_matcher_keeps_the_actual_assertion`
- `matcher_computation_and_asserted_result_have_different_runtime_grip`
- `discarded_matcher_cli_controls_reject_false_credit_and_retain_consumers`
- `fixtures/infection_expected_value_literal`
- `predicate_infection_ignores_boundary_literal_used_only_as_expected_value`
- `predicate_infection_credits_the_same_literal_when_it_is_an_owner_input`
- `predicate_infection_credits_table_row_inputs_but_not_enum_variants`
- `let_bound_owner_argument_is_an_owner_input`
- `let_bound_owner_argument_fails_closed_on_mut_shadowed_or_computed_bindings`
- `owner_input_values_exclude_assertion_expected_values`
- `computed_value_expressions_are_told_apart_from_spelled_values`
- `computed_owner_argument_yields_no_exact_input_value`
- `given_computed_argument_for_compared_parameter_then_boundary_is_unresolved_not_missing`
- `given_literal_inputs_off_the_boundary_then_missing_boundary_is_still_reported`
- `given_local_accumulator_boundary_then_boundary_is_unresolved_not_missing`
- `given_length_of_string_input_boundary_then_boundary_is_observed_only_when_a_row_lands_on_it`
- `unresolved_boundary_input_is_unknown_not_weak`
- `computed_comparison_operand_is_not_its_contained_literal`
- `given_constant_minus_offset_boundary_then_boundary_is_the_offset_value_not_the_offset`
- `given_field_assignment_to_named_constant_then_reversed_predicate_credits_boundary`
- `constant_offset_operands_name_the_constant_and_signed_offset`
- `offset_integer_values_add_only_to_plain_decimal_constants`
- `given_computed_helper_hop_argument_then_boundary_is_unresolved_not_missing`
- `given_both_boundary_operands_unreadable_then_boundary_is_unresolved_not_missing`
- `given_offset_of_opaque_constant_then_boundary_is_unresolved_not_missing`
- `free_identifiers_name_only_the_variables_an_expression_reads`
- `unresolved_boundary_input_is_not_credited_by_a_matching_input_literal`
- `literal_kind_filter_reads_only_the_spelled_boundary_literals`
- `suffixed_or_shifted_arguments_are_computed_end_to_end`
- `table_and_builder_lines_skip_computed_arguments`
- `char_literal_table_rows_are_owner_inputs_end_to_end`
- `computed_builder_argument_is_not_credited_end_to_end`
- `deeply_nested_table_line_is_unreadable_not_a_crash`
- `computed_only_call_with_local_counter_boundary_is_unknown_not_weak`
- `method_call_builder_argument_is_not_credited_end_to_end`
- `all_dropped_boundary_literals_read_the_no_literal_boundary_reason`
- `given_counted_local_boundary_then_boundary_is_unresolved_not_missing`
- `retained_property_table_names_the_missing_empty_slice`
- `slice_elements_are_not_slice_lengths_and_empty_rows_are_observed`
- `unreadable_or_skippable_slice_tables_withhold_missing_empty_claims`
- `helpers_aliases_and_opaque_macros_cannot_supply_partial_slice_evidence`
- `equality_keeps_the_matching_table_witness`
- `recursive_empty_input_cannot_disappear_from_cardinality_evidence`
- `production_function_pointer_input_cannot_disappear`
- `hidden_documentation_inputs_withhold_missing_empty_claims`
- `unrelated_documentation_does_not_hide_known_table_inputs`
- `workspace_expansion_limits_withhold_partial_slice_evidence`
- `ignored_fallible_closure_cannot_credit_skipped_slice_rows`
- `fully_executed_slice_table_needs_no_assertion_for_activation`
- `unresolved_calls_cannot_credit_skipped_slice_rows`
- `fallible_slice_observations_cannot_credit_later_rows`
- `fixtures/rust_slice_table_boundary`
- `fixtures/rust_slice_table_zero_elements`
- `fixtures/rust_multi_line_dropped_conjunct`
- `fixtures/rust_slice_table_try_exit`
- `fixtures/rust_slice_table_call_exit`
- `infection_unknown_hint_claims_a_sink_only_when_propagation_is_yes`
- `fixtures/boundary_named_constant`
- `same_file_constant_boundary_is_observed_at_its_literal_value`
- `argument_naming_the_constant_is_the_boundary_by_identity`
- `constant_not_pinned_to_the_owner_file_fails_closed`
- `argument_naming_a_test_file_constant_of_the_same_name_is_not_the_boundary`
- `given_test_file_declaring_its_own_same_name_constant_then_identity_is_not_credited`
- `a_test_file_declaring_the_same_constant_name_may_shadow_the_owner`
- `named_constant_counts_attribute_prefixed_declarations`
- `predicate_infection_names_an_unmatched_constant_boundary`
- `named_constant_reads_one_same_file_integer_declaration`
- `named_constant_fails_closed_on_computed_duplicate_or_mutable_declarations`
- `constant_operand_names_and_arguments_match_by_identity`
- `given_literal_input_at_same_file_constant_value_then_equality_boundary_is_observed`
- `given_inputs_off_the_same_file_constant_value_then_equality_boundary_names_its_value`
- `given_argument_naming_a_declared_constant_then_equality_boundary_is_observed`
- `given_constant_not_declared_in_owner_file_then_boundary_is_a_named_limitation`
- `fixtures/radix_literal_boundary_off`
- `fixtures/radix_literal_boundary_match`
- `scalar_values_read_a_radix_prefixed_integer_as_one_literal`
- `scalar_values_leave_non_radix_zero_prefixed_text_alone`
- `scalar_values_radix_literal_spellings_never_collapse_to_zero`
- unit coverage for local flow sink families: predicate-to-return,
  predicate-to-error, match-arm result, output field, event/outbound call,
  state write, persistence write, log message, configuration change, and
  unknown propagation fallback
- `fixtures/tail_comparison_boundary`
- `predicate_that_is_the_owner_tail_flows_to_the_returned_value`
- `predicate_tail_sink_fails_closed_off_the_bare_returned_comparison`
- `predicate_tail_with_a_trailing_comment_still_flows_to_the_returned_value`
- `given_direct_field_assignments_from_named_constant_boundaries_then_values_are_observed`
- `given_other_object_or_field_assignments_then_boundary_value_is_not_credited`
- `given_similarly_named_constant_then_equality_boundary_stays_missing`
- `given_assignment_only_in_unrelated_helper_or_test_then_value_is_not_credited`
- `given_direct_field_assignment_with_opaque_rhs_then_names_field_assignment_limitation`
- `given_control_flow_nested_field_assignment_then_boundary_value_is_not_credited`
- `given_mutable_borrow_after_field_assignment_then_stale_value_is_not_credited`
- `structural_delimiter_lines_are_recognized`
- `probes_for_file_skips_brace_and_else_lines_of_new_function`
- `probes_for_file_keeps_lone_structural_line_hunks`
- `an_item_level_closing_brace_seeds_no_probe_but_one_inside_a_function_does`
- `probes_for_file_keeps_structural_line_closing_outside_block_in_mixed_run`
- `lone_else_split_hunk_is_not_no_behavioral_candidates`
- `multi_line_attribute_entries_seed_no_probe_but_the_same_text_as_code_does`
- `attribute_continuation_lines_cover_the_span_and_fail_closed`
- `multi_line_use_entries_seed_no_probe_but_the_same_text_as_code_does`
- `use_continuation_lines_cover_the_span_and_fail_closed`
- `an_identical_line_inside_a_replacement_block_seeds_no_probe`
- `identical_line_suppression_is_fail_closed`
- `identical_line_pairing_never_hides_reorders_or_block_moves`
- `a_manual_let_else_rewrite_pairs_its_diverging_statement`
- `manual_let_else_pairing_is_fail_closed`
- `manual_let_else_pairing_requires_an_unqualified_adjacent_some_pattern`
- `a_reversed_let_else_pattern_never_pairs`
- `a_neighbouring_functions_arm_never_pairs`
- `a_scrutinee_with_an_equals_sign_still_pairs`
- `a_pattern_with_an_equals_sign_never_pairs`
- `multiline_builder_chain_setup_row_is_dropped_beside_the_assertion`
- `multiline_setup_row_stays_unless_it_is_a_bare_unwrap_chain_beside_an_assertion`
- `keyword_probe_tokens_do_not_relate_tests_by_name`

A private, plain `extern crate name;` line seeds no probe: like a private `use`
import it only links a crate and holds no behavior a test could notice
(#14403). A visibility-qualified form (`pub extern crate foo;`) re-exports the
crate under the module's path, like a visible `use`, and keeps its probe; so do
the renaming form (`extern crate core as std;`, `extern crate self as name;`)
and a line with any trailing code. The rule reads one line on either diff side, so a removed
`#[macro_use]` + `extern crate foo;` pair also seeds no probe, matching the
existing `#[macro_use] mod name;` behavior; a macro that pair brought into scope
is a known limitation, not a reported change.
- `plain_extern_crate_is_ignored_but_a_rename_is_not`
- `diff_producer_ignores_plain_extern_crate_but_probes_a_rename`

The entries of a multi-line `#![..]`/`#[..]` attribute (a lint list, a `cfg_attr`
argument list) are attribute text, like the single-line form, and seed no probe
on either diff side (#10089). The closing line counts only when nothing follows
the bracket, and an unclosed attribute marks nothing.

The entries of a multi-line `use a::{ .. };` or `pub use a::{ .. };` declaration
are import text, like the single-line form, and seed no probe on either diff
side (#8389). The openers are exactly the single-line forms already skipped, so
a visibility-qualified re-export (`pub(crate) use`) keeps its probes on every
line. The closing line counts only when nothing follows the `;`, and a
declaration that never closes, closes outside its braces, or holds a character
no `use` tree can hold marks nothing. Import-shaped tokens inside a
token-observing macro such as `stringify!` are that macro's data and keep
their probes.

Related-test name tokens come from the changed expression's identifiers. A Rust
keyword (`return`, `while`, `loop`, ...) is syntax and never a name token, and
the substring fallback applies the same generic/common-word gate as the
word-boundary path (#9172), so a test named `ready_return` or `wait_while` does
not make an uncalled owner read `weakly_exposed`. Words inside string literals
remain name tokens; that residual is tracked in #9172.

An added line of only closing braces (`}`, `};`, `},`) that lies outside every
indexed function span, in a file that has indexed functions, seeds no probe
(#10090). It is an exception to the structural-line rule above (a line closing
a block opened outside its run keeps its probe): at item level such a closer
delimits a `trait`, `impl`, `mod` or `struct` body, and diff alignment often
reports an existing item's closer as added when items are appended after it. A
closer on or inside a function span (including its `end_line`) keeps its probe
(#4216), and so does any file with no indexed function or no file facts. The
helper checks the line's position, not the kind of item it closes. The removed
side is unchanged.

A closers-only added line that is its function's `end_line` also seeds no probe
when Git's diff slider moved it (#15270). This happens when an item such as
`agent stub --write`'s test module is appended right after a function. Git then
reports the function's unchanged `}` as the first added line and leaves the
appended item's identical closer as context. All of the following must hold:

- the line starts a contiguous added run of more than one line;
- the line right after that run is unchanged;
- that context line is byte-identical to the added line, ignoring only a CRLF
  carriage return;
- that context line is an item-level closer in the sense above.

Any other function-end closer keeps its probe. That includes an indented
method closer followed by its `impl`'s closer, and a closer whose run has a gap.

`ripr pilot` and `ripr agent brief` read the changed lines of a Rust file the
same way as the next paragraph says for `check` (#16230), from the file in the
tree, and keep the diff as Git wrote it when that file is not the diff's new
side.

Before probes are seeded, `check` also re-pairs the unchanged end of an edited
function (#21997). When code is appended after the function, Git may match the
function's old last lines (`}`, or `Ok(())` and `}`) with the same text at the
end of the appended code, and report the function's own end as added. The match
is swapped, so the end reads as unchanged and the appended lines as added, when
all of the following hold:

- below the last unchanged line above the function's end, the first old line
  that Git matched further down starts the rest of the same old function. The
  same function means that the two stand in the same modules and the same `impl`
  or trait, and one of two things. Either they have one name, and the new file
  has no more functions there under that name than the old one. Or the unchanged
  line above is inside the function on both sides, and no function of the new
  file has the old name. A helper pulled out above `scaled` is not `scaled`, a
  second `store` is not the first, and neither is a `store` of another type or a
  test named `store`. Limits: two functions of one name and place that trade
  places are not told apart; a function emptied and renamed below an edited copy
  in the same `impl` or module (or nested in functions of it) reads as a new
  empty function beside the edited one; and beside an added twin (another
  `#[cfg]`) or in an `impl` that changed its type, the function's end stays as
  Git showed it;
- every old line from there to the old function's end is unchanged text, and the
  new function ends with exactly those lines;
- both files parse, and the old file can be rebuilt from the diff.

The result is a diff of the same two files with as many added and removed lines
as Git's. No line is dropped: an appended production function's own end is
probed as new code. When a statement was deleted just before the end and the
appended test repeats it, Git shows no removed line, so the second condition
fails and the function's end keeps its probe as the only sign of the deletion.

A removed line inside a function whose last line is unchanged is not paired, by
a shared word or by equal characters, with an added line below that last line.
A value deleted at the end of one function therefore keeps its probe when the
next function uses the same name (`self`), and so does a statement moved into a
helper right below the function. A tail expression replaced by a call to a new
helper that holds it keeps its own rule (#17432).

Whether a removed line was test code is read from the old file, rebuilt from the
diff (#22044). Git can place a deleted production line between the lines of a
test added in the same change; it keeps its probe, and no added test line is
paired with it. Without a readable old file the place in the new file decides.

An added line that only opens a container whose contents carry their own probes
gets no finding for its opening text (#22053, #22051). There are two:

- the header of an inherent `impl` block with no attribute but doc comments and
  no computed const argument, when every line of the block is added;
- the opening line of a `match` that is a statement or the last value of a
  block, whose scrutinee only names a value (`*self`, or a path or a field read,
  behind `&` or parentheses, with no type or const argument), when every line of the
  enclosing function is added and the old file neither declares a function of
  that name nor spells the same arms. Git can match an edited function's old text
  with a copy beside it, so an added function is not new when either was there.

In both, the opening must fill its line or lines. No two items or arms may share
a line, each item must hold a probe of added code, and each arm must hold a
`match_arm` probe on the lines of its pattern, other than one for the opening of
another `match`. A probe in an arm's body says nothing about choosing the arm. A
blank line or a lone closer may read as unchanged.
Both sides of the file must parse. The later lines of a header wrapped over
several lines keep their own probes.

An `impl Trait for V {` header, a scrutinee that computes something and an
opening line with an old text keep their probes. So does a `match` that something
around it uses (`total += match k {`, `let x = match k {`, `0 => match k {`,
`match k { .. }?`), because that probe can be the only one the rest of the line
has. Limits: a field read through a type's own `Deref` counts as naming a value;
a function moved from another file with its scrutinee edited on the
way reads as new here, and so does one in this file that was renamed, with its
scrutinee edited and any difference in the text of its arms, beside a copy of
the old one.

A changed line that opens with the `impl` keyword (optionally `unsafe`) and holds
no body brace, `;` or `fn ` is the first line of a rustfmt-wrapped `impl` header
(`impl<Item, const N: usize> Drop` before `for Holder<Item, N>` and `{` on later
lines). It declares only, so it seeds a single `static_unknown` probe like a
one-line `impl ... {` header (#8389) and never `field_construction` for a
const-generic bound or `call_deletion` for a generic attribute (#10244).

A one-line `type` item (a trait's associated type `type Eq: CmpEq;` or
`type Item;`, an impl binding `type Eq = __m128i;`, or a type alias
`pub type Map<K> = BTreeMap<K, u8>;`) declares a type and runs nothing. It
seeds a single `static_unknown` probe, like an item header, and never
`field_construction` for its `name: Bound` text (#14429). A line that does not
end the item with `;`, joins a second statement, or whose type holds an
expression (a block, a macro, or any array length such as `[T; 4]`) keeps its
ordinary families.

## Implementation Mapping

Current and planned modules:

- `analysis`: diff loading, file facts, probe generation, classification
- `domain`: probes, RIPR evidence, oracle strength, exposure class
- `output`: human, JSON, GitHub, future SARIF rendering
- `lsp`: diagnostics, hover, actions

## Metrics

- fixture pass rate
- unknowns with stop reasons
- oracle kind recognition rate
- flow sink identification rate
- activation value extraction rate
- static runtime by mode
