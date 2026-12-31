# RIPR-SPEC-0348: pure reformats seed no probes

Status: proposed

Owner: product / analysis

Created: 2026-10-22

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #9450 (ux(check): formatting-only rewraps and reindents seed probes and lead Start-here)
- #14760 (Start here picks a line that only uses a table renamed in the diff)
- #15931 (writing `Self` for the implementing type is reported as changed behavior)
- #20250 (one call added to a method chain reported every line of the chain)
- #20251 (a private name renamed throughout its file is reported as changed
  behavior in Rust, Python and TypeScript)

Linked PRs:

- None yet

Support-tier impact:

- None. Probe seeding narrows (Rust diffs; Python and TypeScript diffs for
  Rules 4, 7, 9 and 11 only); no exposure state, language
  support tier, or output schema changes. Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` and
  `.ripr/traceability.toml`.
- No threshold, schema, or runner change. Golden fixtures whose diffs are
  pure reformats may lose findings; each such fixture must be reviewed
  individually rather than re-blessed in bulk.

## Problem

`ripr check` seeded probes for formatting-only edits. Witnessed on current
main with a scratch crate: splitting

```rust
pub fn add(a: i64, b: i64) -> i64 { a + b }
```

across three lines with identical tokens produced two probes — one exposed,
one `static_unknown` — and Start-here led with "limited by static analysis".
`cargo fmt`-style rewraps are routine in real pull requests, so findings on
them train developers to ignore the tool.

The behavior-neutral machinery in
`crates/ripr/src/analysis/probes/diff.rs` almost covered this:
`is_behavior_neutral_rewrap` joins an uneven replacement block's token
streams, but deliberately required an actual respelling, leaving pure
reformats "to the rest of the analysis". Nothing downstream neutralizes a
pure rewrap: `identical_replacement_lines` requires byte-identical lines,
which a split or join never produces. The 1:1 path,
`is_behavior_neutral_respelling`, trims both sides and then requires the
trimmed texts to differ, so a reindent-only replaced line also seeded a
probe.

## Behavior

### Rule 1: an uneven replacement block with an identical joined token stream is neutral

Before: `is_behavior_neutral_rewrap` returned true only when some line also
respelled (`core::i32::MAX` -> `i32::MAX`, `Chunk` -> `Chunk<'_>`).
After: it returns true whenever the two sides join — under the existing
`join_tokens` normalization — to the same `neutral_spelling` result,
including when they join to byte-identical text (a pure reformat). No probe
is seeded on either side of the block.

`join_tokens` drops spaces only at wrap points, so a one-line body split at
its braces (`{ a + b }` over three lines) needs one more comparison: both
joined sides with bracket-adjacent spaces squeezed (`{a + b}`) must also
agree. That squeezed comparison fails closed when any line in the block
holds a single quote, because a space can be character-literal content;
interior spacing elsewhere is kept, so `a & &b` and `a && b` still differ.

### Rule 2: a 1:1 replaced pair differing only in surrounding whitespace is neutral

Before: `is_behavior_neutral_respelling` returned false for trim-equal
pairs. After: a pair whose raw texts differ while their trimmed texts are
equal is a pure reindent and is neutral. A byte-identical pair still returns
false there; identical lines are suppressed by the separate
`identical_replacement_lines` path, and the respelling predicate keeps its
"some respelling actually differs" meaning for its unit contract.

### Rule 3: every existing fail-closed guard is unchanged

Neutrality still requires all of:

- block length within the existing `MAX_REWRAP_LINES` bound on both sides;
- no line on either side holding a quote, comment marker, or
  token-observing macro (`stringify!`, `assert!`, `dbg!`, ...), judged by
  the existing per-line prose check plus the caller's whole-file
  `prose_lines` sets (multi-line string continuations and token-macro
  continuation lines stay probed);
- the `join_tokens` token-boundary conservatism: `a & &b` does not join to
  `a && b`, separated range dots stay apart, word boundaries are kept;
- no line holding a position-observing macro (`line!`, `column!`): each
  expands from the source position it sits at, so moving the line moves
  its value even when every token is unchanged. The caller's whole-file
  `prose_lines` sets carry each invocation's full span (name through
  closing delimiter), so a name and its `!` split across lines — where no
  single line names the macro — is guarded too;
- no line holding a whitespace character literal (`' '` or a real tab
  between quotes): joining collapses whitespace runs and would erase the
  literal's content from the comparison;
- neither comparison ever merges two puncts into one joint punct that
  macro matching distinguishes: the squeezed comparison touches only
  delimiters (a delimiter bounds its token group, so spacing beside it is
  invisible even in a token tree), and `join_tokens` keeps a wrap-point
  space before `,`/`;` when the preceding character is another punct
  (`-` `,` never becomes `-,`); numeric-dot wrap points retain their
  whitespace so separate `1` / `.0` or `1.` / `0` tokens never become a
  floating-point literal. Ambiguous numeric-dot contexts stay probed.

Known residual: position sensitivity that no token names — a
`#[track_caller]` callee returning `Location::caller()`, or the location a
`panic!` captures — still reads as neutral under a rewrap. Detecting it
needs call-graph attribute resolution, which this claim does not build;
the guards above cover the position-observing macros whose values are
computed directly from source position.

A token change inside a rewrap (`a + b` -> `a + c`) still seeds its probe.

### Rule 4: a line that only applies an in-file rename the diff establishes is neutral

A 1:1 replaced pair whose only differences are identifiers renamed at their
declaration in the same file's diff seeds no probe on either side, and the
declaration line itself seeds none (`static HEADER_NAME_MAP` ->
`static TOKEN_MAP` with `HEADER_NAME_MAP[b as usize]` -> `TOKEN_MAP[b as
usize]`). `crates/ripr/src/analysis/probes/identifier_rename.rs` owns the
decision. The rename is established only when all of these hold:

- exactly one `static`, `const`, `fn` or `type` declaration line changes
  only its name (`struct`/`enum` names reach derived `Debug`; `main` and
  foreign items inside an `extern "ABI" { .. }` block are bound by
  spelling);
- the whole item, through its item-level `;` or a `fn` body's closing `}`,
  is byte-identical after the respelling;
- the old name no longer appears in the new file's code and the new name
  did not appear in the old file's code;
- no other indexed file of the workspace spells either name outside comments
  and strings (#20288): a glob import there can turn a constant pattern into
  a catch-all, or send a call to the prelude's `drop`, with the build still
  green;
- every attribute directly above the declaration, across blank lines, is
  name-blind (`inline`, `cfg`, `allow`, doc, ...);
- neither name is spelled after `::`, as a field, inside any macro
  invocation or `macro_rules!` body, or inside a `struct`/`enum`/`union`
  body, where the same spelling may name something else or be printed;
- neither name is spelled after `.`, unless the item is declared at file level
  or directly in a `mod` block. `.name` never means such an item, so
  `chars.skip_while(..)` beside a free `fn skip_while` does not stop its
  rename; a line that respells a `.name` is itself never neutral;
- neither file names an identifier starting with `stringify`,
  `concat_idents`, `type_name`, `paste` or `function_name`.

A use-site pair is neutral only when every differing identifier is an
established rename and the rest of the raw line is byte-identical. A
rename whose declaration and use sites sit in different files stays
probed.

Python and TypeScript files follow the same rule for names no other module
can use. The renamed lines seed no probe when every differing identifier is an
established rename and every other byte is identical;
`crates/ripr/src/analysis/language/private_rename.rs` owns that comparison and
each adapter proves the rename from its own parser. In both languages the
declaration's line changes only the name, the file declares the name once at
top level, the old name is gone from the new file, and the new name was not in
the old one, comments and strings included. The file also uses the name outside
its declaration: an unused private name is reached some other way, such as a
registry that collects a prefix or a configured `jsxFactory`. A function's call to
itself counts as a use.

- Python (`language/python/private_rename.rs`): a top-level undecorated `def`
  or `NAME = value` (annotated or not) whose old and new names both start with
  exactly one underscore.
  - The name is never an attribute, a parameter, a keyword argument, part of
    an import, or in a string's text (`f"{_x=}"`, or `'_' 'x'` once joined; an
    ordinary `f"{_x}"` is a read). Under `from __future__ import annotations`
    it is in no annotation either: Python keeps that text.
  - No other Python file ripr reads spells either name: one that spells the
    new name may patch it (`mod._new = stub`). No `.pyi` beside the file and
    no `pyproject.toml` or `setup.cfg` above it spells the old name. A file
    ripr tried and failed to read keeps the lines, and so does a symlink in
    place of one of these.
  - The file has no star import, and nothing that reads names at run time:
    `globals`, `locals`, `vars`, `dir`, `eval`, `exec`, `inspect`,
    `__dict__`, `sys.modules`, frame access, `.__name__`, or a `getattr`
    whose name is not a plain string. It has no non-ASCII identifier, which
    Python may normalize to another spelling (one inside an f-string in a
    lambda default, a `case` pattern or an `except` header is not seen;
    parameter annotations and `type` alias values are read in the private-rename
    f-string scan only, not the shared argument walker).
- TypeScript and JavaScript (`language/typescript/private_rename.rs`): an
  unexported top-level `const`, `let` or `function` of a file that imports or
  exports something.
  - The name is never a JSX tag or attribute, a property, a shorthand
    property, a label, an export specifier, or in a string, template text,
    JSX text or regular expression.
  - No function or class is assigned to it later, it does not hold a class,
    it is not a name compiled JSX refers to (`React`, `h`), and the file does
    not call `eval` or write a variable's name with an escape (`N\u0045W`).
- In both, a renamed function is only ever called. Passed as a value it
  carries its own `__name__` or `.name`.

A file whose diff renames more than 32 such names keeps all their lines. Not
covered, and so not reported: a stack trace or log format that prints the
function's name; and a user of the private name that ripr does not read, such
as a notebook, a script in a skipped directory (`build/`, `env/`), a test that
looks a TypeScript name up by its text (`rewire`), another file that builds a
Python name from parts or collects names by prefix, or a configured
`jsxFactory` that the file also uses itself.

### Rule 5: `Self` written for the implementing type's own name is neutral

Inside `impl Shell { .. }` or `impl Generator for Shell { .. }`, `Shell::Bash`
and `Self::Bash` name the same item (the `clippy::use_self` cleanup). A 1:1
replaced pair whose only differences trade `Self` with one type name seeds
no probe on either side, in both directions.
`crates/ripr/src/analysis/probes/self_type_respelling.rs` owns the decision
and reads both files with the syntax parser. The pair is neutral only when
all of these hold on each side:

- the two lines are byte-identical apart from the traded identifiers, and
  every trade on the line uses the same type name;
- the token is code, not comment, string or macro input (`dbg!(Shell::new())`
  prints its tokens), and is the unqualified first segment of a path with no
  generic arguments;
- the innermost enclosing `impl` implements exactly that bare name: not
  `Shell<T>`, `&Shell`, `Box<Shell>` or a qualified path;
- only the associated item that holds the token sits between it and that
  `impl`, no enclosing block declares an item or `use`, no generic
  parameter or binding pattern in that item spells the type name, and the
  item, the `impl` and every module around it carry only token-blind
  attributes (`inline`, `cfg`,
  `allow`, `doc`, ...), so no attribute macro receives the spelling;
- the scope that holds the `impl` (file, module or block) itself declares
  the name as a `struct`, `enum` or `union` without generic parameters, and
  declares or imports nothing else under that name. A defaulted parameter
  lets `Wrap::new()` infer what `Self::new()` fixes, and a type alias or a
  renamed import can hide one;
- a path that is the name alone in value position (`Shell(n)`, a `Shell(x)`
  pattern) additionally needs that declaration to be a tuple or unit
  `struct`. Beside a type alias, a function of the same name makes
  `Shell(n)` another item than `Self(n)`;
- both files parse without error and neither line holds a position macro.

Non-claim: a type declared in another file than its `impl` is not read, so
its respelling stays probed.

### Rule 6: a statement the edit also re-wraps probes only its edited lines

Adding one call to `a.chars().filter(..).collect()` makes rustfmt split the
chain, so the diff holds every line of the statement. Inside one uneven
replacement block, an added or removed line that holds only tokens both
sides share seeds no probe. For code added or edited in place, that is what
Git would show had the old statement already been wrapped. A pure insertion
changes no old token, so its removed lines seed nothing and the added line
carries the edit.
`crates/ripr/src/analysis/probes/rewrapped_statement.rs` owns the decision
and reads both files with the syntax parser:

- both files parse without error and the block sits in a function body on
  both sides;
- when both sides hold the same number of whole statements, they are compared
  pair by pair by position; otherwise the block is compared as one run of
  tokens;
- shared tokens are those before the first and after the last difference. A
  line between two edits of one statement keeps its probe;
- when equal neighbouring tokens allow several readings of one insertion
  (`.b().c()`), the reading on the fewest lines is used;
- comments and a trailing comma before a closing delimiter are not
  differences. A one-element tuple's comma is, and so is one inside a macro;
- every line that holds a changed token keeps its probe;
- an edit that leaves fewer tokens than it replaced, such as a call removed
  from a chain, has no new line that stands for the removed code. When a
  statement is joined onto fewer lines and code is only added, the added code
  shares its line with code that did not change. In both cases the whole
  statement is left as it was;
- limit: when one edit removes a call and adds at least as many tokens
  elsewhere in the same statement, only the lines between and around those
  tokens are reported, and the removed call is not named on its own;
- when the edit sits in a match arm, on another line than the arm's `=>`, the
  line with that `=>` keeps its probe too: it carries the arm's finding and its
  `after:` row (RIPR-SPEC-0122);
- a line shared by two statements is left out only when neither changed on
  it;
- when a changed token sits in an attribute or a `use`, or the changed tokens
  sit only on lines that seed nothing themselves (`} else {`, a line of
  closers), the whole block is left as it was, so the edit cannot lose its
  last finding;
- a statement with a line inside a position-observing, token-observing or
  custom macro is left as it was.

`MAX_REWRAP_LINES` does not bound this rule: a longer statement whose tokens
all match is a pure re-wrap.

### Rule 7: a TypeScript or JavaScript line that was only re-indented has no finding (#21326)

Wrapping code in a block re-indents its lines, and git reports each of them as
removed and added again. The wrapper is the change, so a line inside it whose
text is otherwise unchanged gets no finding, neither on the new side nor on the
old side. Unwrapping code is the same change in reverse.

The adapter drops such a finding only when all of these hold:

- within its replaced block the line pairs with an old line of the same trimmed
  text, and the pairs keep their order (a longest common subsequence);
- every bracket that encloses it on one side only was opened by a changed line
  that has a finding of its own. A header wrapped over several lines counts as
  one: a finding on any of its lines answers for its body;
- such blocks are on one side only: the line was wrapped or unwrapped. A line
  that left one block and entered another (`.catch((e) => {` rewritten as
  `.then(ok, (e) => {`) sits in new behavior and keeps its finding;
- the line before it is the same on both sides, or does not decide whether the
  next line runs (an `if (ready)` without braces does), or has a finding of
  its own;
- neither line sits in a template literal, block comment or string that crosses
  a line break, where indentation is content. JSX text does not count, because
  JSX drops its leading whitespace;
- both files parse, and the old file can be rebuilt from the diff.

A line that moved into a block ripr reports nothing about, or across a closing
brace, therefore keeps its finding.

### Rule 11: a Python, TypeScript or JavaScript line that only a formatter or a style rule rewrote has no finding (#23485)

`black`, `prettier` and style rules such as `eslint --fix` change how a statement
is spelled and not what it does. Both versions of a file are read as syntax
trees, and a finding goes when every statement on its lines is the same tree on
the other side. The parser already leaves out quotes, commas, semicolons,
parentheses that group nothing new and line breaks. These also count as one
spelling:

- both languages: an `else` after a branch that ends in `return`, a throw,
  `break` or `continue`, and the same statements after the `if`;
- Python: `not a in b` and `a not in b`, `not a is b` and `a is not b`,
  `return None` and `return`, `if a:` around only `if b:` and `if a and b:`,
  `u"a"` and `"a"`, a `pass` beside other statements, and what `pyupgrade`
  rewrites: `"{}".format(a)` and `f"{a}"`, an f-string without fields and the
  plain string, `super(C, self)` in a method of `C` and `super()`,
  `class C(object)` and `class C`, `IOError` or `EnvironmentError` and
  `OSError`;
- TypeScript and JavaScript: braces around one statement, `else { if .. }` and
  `else if ..`, `(x) => { return y; }` and `(x) => y`, `{ a: a }` and `{ a }`,
  quotes around a property name, `let` and `const` for a name no code writes,
  and line breaks in JSX text.

Statements are paired in order, and functions and classes by name. Of a pair that
differs, only the statement lists inside it are compared further, so an edit
keeps its own lines and those of the headers around it (`if size > limit:`), and
loses the others that were only rewritten.

The `pyupgrade` pairs count only where the names are the builtins: a module that
binds `super`, `object` or `OSError` itself or imports `*` keeps its findings,
and so does a decorated class or one whose name is bound twice. `format` reads
all its arguments before it formats one, an f-string takes them in turn, so
`"{} {}".format(x, x.pop())` and `f"{x} {x.pop()}"` stay different: only the
first argument may be a call.

These keep their findings: a line that also holds a statement that differs, a
rewrite whose meaning rests on a type or a method (`"%s" % a` and `f"{a}"`,
`var` and `let`), a file whose directives (`"use strict"`) changed, and a file
that does not parse on one side.

### Rule 8: a Rust line that was only re-indented has no finding (#21334)

Wrapping Rust code in a block (`if ready {`, `for item in items {`, a new
`match` arm) re-indents its lines, and git reports each of them as removed and
added again. The wrapper is the change, so a line inside it whose text is
otherwise unchanged gets no finding, neither on the new side nor on the old
side. Unwrapping code is the same change in reverse. This is the Rust form of
the TypeScript rule of #21326.

`crates/ripr/src/analysis/probes/reindented_lines.rs` drops such a probe only
when all of these hold:

- within its replaced block the line pairs with an old line of the same trimmed
  text, and the pairs keep their order (a longest common subsequence);
- every bracket that encloses it on one side only was opened by a changed line
  that has a probe of its own. A header wrapped over several lines counts as
  one: a probe on any of its lines answers for its body;
- such blocks are on one side only: the line was wrapped or unwrapped. A line
  that left one block and entered another, or whose blocks did not change,
  keeps its probe;
- the line before it is the same on both sides, or does not decide whether the
  next line runs (an `else` or `Some(x) =>` without braces does), or has a
  probe of its own;
- neither line is inside a multi-line string literal or opens one, where
  indentation is content, and neither holds a position macro (`column!`), a
  token macro (`stringify!`) or a workspace macro invocation;
- the line's findings on the two sides share a family, when both sides have one.
  Equal text can be different code: a struct literal's field `T: Clone,` and a
  `where` bound `T: Clone,` both keep their findings;
- the whole statement around the line is the same code: each of its lines pairs
  with a line of the old statement, and no line of either is left over. A
  finding stands on one line and can cover more, so an argument, a closing `?`
  or a `macro_rules!` body that changed further down keeps it. The body of an
  `if`, a loop or a `match` that is a statement of its own is not counted,
  because its lines have findings of their own;
- the line is code on both sides. Text that was inside a block comment is not;
- both files parse, and the old file can be rebuilt from the diff.

A line that moved into a block ripr reports nothing about, such as a bare `{`
block, therefore keeps its finding.

### Rule 9: a Python line that was only re-indented has no finding (#21333)

The same reading for Python, where the indentation is the block, so unchanged
text alone never shows that a line still runs under the same conditions. The
adapter drops the finding on a re-indented line only when all of these hold:

- the line pairs with an old line as in Rule 7;
- the diff purely wrapped or purely unwrapped it: the line did not leave one
  block and enter another;
- every block and bracket it entered or left belongs to a statement this diff
  added or removed that has a finding of its own. A finding on any line of any
  header the diff added to a compound statement answers for all of it, so the
  `except` line answers for the body of a new `try:`;
- the line does not sit inside a string that crosses a line break and does not
  follow a backslash;
- both files can be read, and the old file can be rebuilt from the diff.

A line that leaves an `if` that stays, that moves from one branch to another,
or that enters a block ripr reports nothing about keeps its finding.

## Required Evidence

- Unit: `is_behavior_neutral_rewrap` accepts `["let a = b;"]` against
  `["let a =", "b;"]` (was rejected as a pure reformat).
- Unit: `is_behavior_neutral_respelling` accepts a reindent-only pair and
  still rejects the byte-identical pair.
- Block level: a one-line function split across three lines, and the reverse
  join, seed no probes; the same split with one token changed still seeds a
  probe.
- Live: the scratch-crate witness in #9450 reports no findings for the
  formatting-only edit.

## Non-Goals

- No change to probe classification, exposure states, or Start-here ranking.
- No whole-file formatting detection; only the diff block already judged.
- Blocks beyond `MAX_REWRAP_LINES` stay probed unless Rule 6 reads them.
- Rule 6 does not change how the remaining line is classified.

## Acceptance Examples

1. `pub fn add(a: i64, b: i64) -> i64 { a + b }` split over three lines:
   no probes, no findings.
2. The reverse join of a three-line body into one line: no probes.
3. The same split with `a + b` changed to `a + c`: the probe is kept.
4. A line changed only by indentation inside an even replacement run:
   no probe.
5. A rewrap whose block contains a string literal or a `stringify!`
   continuation: still probed.
6. A table renamed at its declaration with its values unchanged and its use
   site respelled: no probe on either line; the diff's real change keeps
   its probe.
7. The same rename with a changed body, a pre-existing new name, a remaining
   old-name use, a name-observing attribute, a same-spelled field, method,
   variant or macro token: the use site keeps its probe.
8. `Shell::Bash =>` respelled `Self::Bash =>` inside `impl Generator for
   Shell`, and the reverse: no probe on either line; a real change in the
   same diff keeps its probe.
9. The same respelling for another type's name, with another token changed,
   inside `dbg!`, in an `impl` for `&Shell`, in a nested `impl`, under a
   shadowing generic parameter, under an attribute macro, outside any
   `impl`, for a type declared with generic parameters, behind an alias or
   an import, or in another file, or as the bare value `Shell(n)` where no
   tuple or unit `struct` beside the `impl` owns the name: still probed.

10. `.flat_map(char::to_lowercase)` added to a one-line chain that rustfmt
    then splits over five lines: one finding, on the added call. Two such
    statements side by side: one finding each.
11. A call removed from a chain while it is split or joined, alone or beside
    a second edit, and a call added while the chain is joined: the statement
    keeps every probe it had without this rule.
12. A private name renamed at its declaration and every use, in Rust, Python
    or TypeScript, reports nothing when no other file spells either name (Rust
    and Python), and an edit elsewhere in the commit is still reported.
13. The same rename where the spelling is visible (`#[unsafe(no_mangle)]`, a
    Python function stored in a table, a `{ RE }` shorthand property) is still
    reported.

## Test Mapping

- `crates/ripr/src/analysis/probes/diff/tests.rs`:
  `a_pure_reformat_rewrap_seeds_no_probe_but_a_changed_token_does`
  (examples 1-4 at block level),
  `a_function_body_split_at_its_braces_seeds_no_probe` (example 1),
  `rewrap_squeezes_bracket_spaces_but_fails_closed_on_quotes` (Rule 1
  squeezed comparison and the single-quote fail-closed),
  `rewrap_normalization_keeps_word_boundaries` (pure-reformat acceptance
  plus word-boundary and operator controls),
  `position_literal_and_joint_punct_guards_keep_reformats_probed`
  (position-macro, whitespace-literal, and joint-punct controls),
  `a_split_position_macro_keeps_its_rewrap_probed` and
  `a_reindented_split_position_macro_keeps_its_probe` (a name and `!`
  split across lines stays probed through the rewrap and reindent
  paths).
- Existing guards keep their tests: `a_respelling_inside_stringify_is_not_neutral`,
  `a_prose_line_on_one_side_keeps_a_shifted_rewrap_probed`,
  `rewrap_keeps_separated_dots_apart` (example 5 family).
- `numeric_dot_split_and_join_keep_their_probes` keeps changed numeric-dot
  tokens probed in both directions through the production block route.
- `crates/ripr/src/analysis/probes/identifier_rename_tests.rs` (Rule 4, real
  Git fixtures): `a_proven_rename_seeds_no_probe_but_the_real_change_does`
  (example 6), `a_renamed_function_and_its_callers_seed_no_probe`,
  `a_use_site_that_changes_more_than_the_name_stays_probed`,
  `the_same_use_site_edit_without_a_proven_rename_is_probed` and
  `a_rename_that_may_not_mean_the_same_item_stays_probed` (example 7),
  `renaming_an_entry_point_is_never_proven`,
  `a_method_with_the_free_functions_name_does_not_stop_its_rename`,
  `a_renamed_method_stays_probed_beside_a_member_of_its_name`,
  `a_method_of_an_array_or_const_argument_impl_stays_probed`.
- `crates/ripr/tests/private_rename.rs` (Rule 4 in all three languages, real
  Git fixtures): `a_private_rename_reports_only_the_real_edit_beside_it`
  (example 12) and `a_rename_whose_spelling_is_visible_is_still_reported`
  (example 13).
- `crates/ripr/src/analysis/language/private_rename/tests.rs`,
  `crates/ripr/src/analysis/language/python/private_rename/tests.rs` and
  `crates/ripr/src/analysis/language/typescript/private_rename/tests.rs`
  (Rule 4, the proven and the refused renames).
- `crates/ripr/tests/rust_rename_used_in_other_file.rs` (Rule 4, #20288):
  `a_constant_the_child_still_matches_on_keeps_its_probe`,
  `a_function_the_child_still_calls_keeps_its_probe` and the control
  `a_rename_no_other_file_spells_still_seeds_no_probe`.
- `crates/ripr/tests/self_type_respelling.rs` (Rule 5,
  real Git fixtures):
  `self_for_the_implementing_type_seeds_no_probe_in_either_direction` and
  `a_real_change_beside_the_respelling_keeps_its_probe` (example 8),
  `a_spelling_the_files_do_not_prove_equivalent_stays_probed`,
  `a_name_the_scope_does_not_declare_as_a_plain_type_stays_probed` and
  `a_bare_value_path_needs_the_struct_that_owns_the_name` (example 9).
- `crates/ripr/tests/typescript_reindented_lines.rs` (Rule 7): the wrapped and
  unwrapped body, a wrapped header, an edited line inside the body, and the
  controls that keep their finding.
- `crates/ripr/src/analysis/language/python/restyled_lines/tests.rs`,
  `crates/ripr/src/analysis/language/typescript/restyled_lines/tests.rs`,
  `crates/ripr/tests/python_formatter_only_lines.rs` and
  `crates/ripr/tests/typescript_rewritten_by_formatter.rs` (Rule 11): spellings
  that are one, changes that only look like them, and an edit beside a rewrite.
- `crates/ripr/src/analysis/language/python/reindented_lines/tests.rs` and
  `crates/ripr/tests/python_reindented_lines.rs` (Rule 8): wrapped and
  unwrapped bodies, `try:` and nested blocks, and the controls that keep their
  finding.
- `crates/ripr/src/analysis/probes/rewrapped_statement/tests.rs` (Rule 6):
  `a_call_added_to_a_rewrapped_chain_keeps_only_its_line` and
  `neighbouring_statements_are_compared_one_by_one` (example 10),
  `a_removed_call_leaves_its_statement_whole` and
  `code_added_while_joining_lines_leaves_its_statement_whole` (example 11),
  `an_edit_in_a_wrapped_match_arm_keeps_the_arm_head`,
  `a_trailing_comma_from_wrapping_is_no_edit_but_a_tuple_comma_is`,
  `an_edit_that_seeds_nothing_itself_leaves_its_statement_whole`,
  `a_line_two_statements_share_is_kept_when_either_changed`,
  `a_long_run_of_equal_tokens_is_cut_once`,
  `what_the_parser_cannot_settle_stays_probed`.
- `crates/ripr/tests/rewrapped_statement.rs` (Rule 6, real Git fixtures):
  `a_rewrapped_edit_reports_what_the_already_wrapped_edit_reports` (example
  10) and `a_rewrapped_edit_keeps_a_finding` (example 11).
- `crates/ripr/tests/rust_reindented_lines.rs` (Rule 8, real Git fixtures):
  the wrapped and unwrapped body, an edited line inside the body, a line moved
  into a bare block, a line moved between blocks, a re-indented string, a call
  over several lines that is only wrapped or also changes further down, and a
  call that was a comment.

## Implementation Mapping

- `crates/ripr/src/analysis/probes/diff.rs`: `is_behavior_neutral_rewrap`
  drops the respelling requirement and adds the bracket-squeezed
  comparison via `squeeze_bracket_spaces`; `is_behavior_neutral_respelling`
  treats raw-differing, trim-equal pairs as neutral. Call sites in
  `probes_for_file_with_relations` are unchanged.
- `crates/ripr/src/analysis/probes/identifier_rename.rs`:
  `rename_only_lines` (Rule 4), applied in `probes_for_file_with_relations`
  beside the respelling and whitespace replacement-pair filters.
- `crates/ripr/src/analysis/language/private_rename.rs`,
  `crates/ripr/src/analysis/language/python/private_rename.rs` and
  `crates/ripr/src/analysis/language/typescript/private_rename.rs`:
  `private_rename_lines` (Rule 4), applied before each adapter's added-line
  loop.
- `crates/ripr/src/analysis/probes/self_type_respelling.rs`:
  `self_type_respelled_lines` (Rule 5), applied in
  `probes_for_file_with_relations` after the rename filter.
- `crates/ripr/src/analysis/language/typescript/reindented_lines.rs`:
  `drop_reindented_line_findings` (Rule 7), applied after a changed file's
  new-side and old-side findings are known.
- `crates/ripr/src/analysis/language/python/reindented_lines.rs`:
  `drop_reindented_line_findings` (Rule 8), applied at the same point.
- `crates/ripr/src/analysis/language/restyled_lines.rs`: `restyled_lines` and
  `drop_restyled_line_findings` (Rule 11), applied after the re-indented lines;
  each adapter gives its trees in its own `restyled_lines.rs`.
- `crates/ripr/src/analysis/diff/unchanged_lines.rs`: `unchanged_lines`, the
  pairing Rules 7 and 8 share.

- `crates/ripr/src/analysis/probes/rewrapped_statement.rs`:
  `unchanged_statement_lines` (Rule 6), applied in
  `probes_for_file_with_relations` after the block re-wrap filter.
- `crates/ripr/src/analysis/probes/reindented_lines.rs`:
  `drop_reindented_line_probes` (Rule 8), applied at the end of
  `probes_for_file_with_relations`, once a changed file's new-side and
  old-side probes are known.

## Metrics

- `unit_test_pass_rate`: the mapped tests pass. Target: 100 percent.
