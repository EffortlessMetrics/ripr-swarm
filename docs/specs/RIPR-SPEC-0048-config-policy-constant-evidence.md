# RIPR-SPEC-0048: Config And Policy Constant Evidence

Status: proposed

Lifecycle review: 2026-08-25. Retained as proposed; acceptance remains blocked
on the config/policy evidence item shape and must-not-claim coverage.

## Problem

RIPR can already align presentation-text changes into canonical items, but
changed constants outside that scope can still look like user-facing behavior
when they are only internal configuration, policy metadata, fixture labels, or
proof-lane names.

Config and policy constants need their own evidence class because the same
syntax shape can mean different things:

- a report-visible setting label may need a golden or render assertion;
- a schema key shown to users may need an output observer;
- an internal allowlist label may require no user action;
- a value passed through opaque lookup or generated formatting may be a static
  limitation, not user test debt.

Lane 1 needs a conservative contract that keeps raw findings available while
mapping constants into canonical evidence items with state, actionability,
repair route, and must-not-claim boundaries. Downstream lanes should consume
those canonical items instead of inferring actionability from `exposed` or
`static_unknown`.

## Behavior

RIPR should model changed configuration and policy constants as the
`config_or_policy_constant` evidence class when a diff changes a constant,
static item, enum-like value, or string/number literal that appears to drive
configuration, policy selection, report/schema labels, allowlists, thresholds,
or feature/default metadata.

The class is advisory and confidence-scoped. A changed constant alone must not
create user test debt. RIPR may create an actionable config/policy gap only
when it can identify a supported user-observable behavior path and no observer
or discriminator for that behavior exists.

### Constant Role

Each config/policy record should classify the constant role as:

| Value | Meaning |
| --- | --- |
| `rendered_config_label` | The constant labels config or settings output visible to users. |
| `rendered_policy_label` | The constant labels policy/report output visible to users. |
| `schema_field_label` | The constant names a schema or field that appears in rendered output. |
| `behavior_selector` | The constant selects behavior, validation, routing, or thresholds. |
| `internal_policy_metadata` | The constant is used only for internal policy, proof, fixture, or allowlist metadata. |
| `unknown` | RIPR cannot safely classify the role. |

Role classification must be based on supported local evidence, not names alone.
Names can be weak hints for fixture-backed cases, but they do not prove
visibility, observation, or user debt.

### Visibility

Each config/policy record must classify visibility as:

| Value | Meaning |
| --- | --- |
| `user_visible` | The constant flows to supported user-visible output or behavior. |
| `internal_only` | The constant appears confined to internal metadata or non-rendered policy state. |
| `unknown` | RIPR cannot statically trace the constant to or away from user-visible behavior. |

Supported user-visible paths are conservative and fixture-backed:

- rendered config or settings output;
- rendered report, markdown, or table output;
- schema or field labels shown in output;
- validation or routing behavior with an observable discriminator;
- snapshot, golden, or renderer tests that observe the output or selected
  behavior.

Unsupported paths remain static limitations:

- cross-file indirect formatting without a clear sink;
- macro-generated or generated config output;
- dynamic dispatch or registry lookup;
- opaque helper or table lookup;
- generated schema emission without fixture-backed tracing.

### Observer Or Discriminator Shape

Visible records should identify the strongest observer or discriminator shape
available:

| Value | Meaning |
| --- | --- |
| `snapshot` | A snapshot test observes rendered output containing the constant. |
| `golden` | A golden fixture observes rendered output containing the constant. |
| `report_render` | A report-render test observes the label or value. |
| `schema_render` | A schema/render test observes the field or label. |
| `config_output` | A config/settings output test observes the rendered value. |
| `validation_behavior` | A behavior test observes the validation or routing selected by the constant. |
| `none` | A visible path exists and no observer/discriminator is found. |
| `unknown` | Visibility or topology prevents reliable observer discovery. |

Observer discovery must not overclaim from lexical mention alone. A test that
mentions a constant name without observing output or behavior is not enough to
mark the canonical item observed.

### Gap State And Actionability

Config/policy records map to the shared alignment vocabulary:

| State | Actionability | Meaning |
| --- | --- | --- |
| `actionable` | `add_output_observer` | A visible label/value lacks snapshot, golden, report, schema, or config-output observation. |
| `actionable` | `add_behavior_discriminator` | A visible behavior selector lacks a test discriminator for the selected behavior. |
| `already_observed` | `already_observed` | A supported observer or discriminator already covers the changed output or behavior. |
| `internal_only` | `no_action_internal` | The constant is internal metadata in documented scope. |
| `static_limitation` | `inspect_config_flow` | RIPR cannot trace visibility, output, or behavior topology. |
| `unknown` | `unknown` | The class does not yet provide a sharper state. |

Static limitations are analyzer backlog, not user test debt. Actionable
config/policy items must name the repair kind, target test type or assertion
shape, and verify command when known. Supported actionable items also carry the
normalized top-level `repair_route` object so downstream surfaces consume one
canonical repair contract instead of inferring actionability from raw static
classes or class-specific fields.

### Canonical Grouping

RIPR should group raw findings that describe the same changed constant into one
canonical evidence item:

```text
canonical_gap_id: config_or_policy_constant::<stable-owner>
raw_group_size: <number of contributing raw findings>
group_reason: declaration_and_literal_same_text_constant | same_config_policy_constant | constant_owner_identity
```

Supported grouping includes:

- constant declaration plus assigned literal;
- same-line duplicate raw findings for one constant;
- adjacent declaration/value findings for the same owner;
- line movement where the semantic owner and evidence class remain stable.

Grouping must not merge different constants, different roles, different
behavior selectors, or different evidence classes merely because they share a
literal value or nearby source lines.

### Static Limitation Categories

Config/policy unknowns should use normalized static limitation categories:

| Category | Repair route |
| --- | --- |
| `config_policy_flow_unknown` | Trace the constant to an output, schema, validation, or behavior sink. |
| `config_policy_observer_unknown` | Trace the visible path to snapshot, golden, report, schema, config-output, or behavior tests. |
| `config_policy_internal_only` | Confirm the constant is internal metadata and should not be projected as user debt. |
| `macro_generated_config_output` | Add fixture-backed support for generated config/schema/report output. |
| `opaque_config_lookup` | Add analyzer support or fixtures for the lookup/helper shape. |
| `dynamic_config_dispatch` | Add runtime fixture or static support for the dispatch path before stronger claims. |

These categories are Lane 1 maintenance signals. They should not be rendered as
user failures unless a supported evidence class later turns them into
actionable canonical gaps.

### Unsupported-Flow Expansion Criteria

Unsupported-flow work must be selected from audit data, then narrowed by
fixture coverage before analyzer support changes. The first selected expansion
target is the same-file direct reader (#9871); `opaque_config_lookup` follows it.

| Flow | Current state | Expansion rule |
| --- | --- | --- |
| same-file direct reader (#9871) | Selected before `opaque_config_lookup`. | May move out of `static_limitation` only for a changed `const`/`static` with exactly one same-file declaration, read by name by a production function in the same file whose returned or rendered value contains the constant, called by a related test. The state is `already_observed` only when that test compares the output to an expected value that is independent of the constant (a literal, not the constant or a value computed from it) and the comparison would fail for the changed value. It is `actionable` (`add_output_observer` or `add_behavior_discriminator`) only when the test reaches the reader and its assertion cannot distinguish the changed value (`is_ok`, non-empty, length, or a different field). Any other shape stays a named limitation. |
| `opaque_config_lookup` | Selected second, after the same-file direct reader. | May move out of limitation only for a fixture-backed lookup shape that identifies the changed constant, the lookup owner, a supported output/schema/validation sink, and the observer or missing observer for that sink. |
| generated config or schema output | Limitation. | Remains `macro_generated_config_output` or `config_policy_flow_unknown` until generated output has a fixture-backed source-to-render path and a stable observer shape. |
| macro output | Limitation. | Remains `macro_generated_config_output` until macro expansion or a fixture-backed macro wrapper gives a stable constant owner and sink without reading generated prose as authority. |
| dynamic dispatch or registry lookup | Limitation. | Remains `dynamic_config_dispatch` unless the dispatch target is statically resolved by a fixture-backed registry shape and the selected sink is supported. |
| unsupported cross-file flow | Limitation. | Remains `config_policy_flow_unknown` unless the cross-file edge, sink owner, and observer candidate are fixture-backed and stable across file movement. |

The same-file direct-reader row is selected first because the reach half
already landed (#9990: tests that call a changed constant's reader are related,
reach is `weak`, the class stays `static_unknown`). Before it may promote a
verdict, the fixture and benchmark PR must add must-not-claim cases proving each
of these stays a limitation or keeps its prior state:

- the constant is read through a lookup, environment variable or map (the
  `opaque_config_lookup` row);
- the constant name is shadowed by a local, parameter or pattern binding in the
  reader;
- the constant is declared more than once in the file (associated consts per
  impl, a local `const`; the single-impl associated-constant shape is admitted
  by the extension below);
- the reader sits in another file or behind a `cfg` gate;
- the test's expected value is the constant itself or computed from it
  (self-computed oracle, RIPR-SPEC-0035);
- the constant is only compared in a branch, which belongs to the predicate
  boundary rules, not this row;
- no production function reads the constant (unread constant keeps its
  abstention).

Each positive case needs a runtime mutant label, so the row can be measured in
the verdict corpus (RIPR-SPEC-0219) and the Rust `missed_credit_ceiling` falls
by exactly the rows that flip.

The must-not-claim shapes above are the authored cases
`spec0048-flow-*` (`authored-spec0048-const-flow` and
`authored-spec0048-shape-kit`).

#### Value-flow evaluation (the same-file direct-reader promotion)

The promotion is decided by evaluating, not by naming. For a changed
`const`/`static` whose old and new initializers are both bound literals, the
classifier evaluates the same-file reader on each related test's literal call
arguments twice, once with the old initializer and once with the new, and then
evaluates the test's assertion on each result.

- The declaration is a single changed line (`const NAME: T = expr;` removed and
  re-added); a multi-line declaration is not paired.
- The reader body is one expression over its parameters and the constant:
  literals, parameters, the constant, `+ - * /`, comparisons, `&&`, `||`, `!`,
  parentheses, `min`/`max`, `is_empty`, `len`, and `format!` whose arguments are
  the same terms. Any control flow (`if`, `match`, loops), `let`, call, lookup,
  cast or other method makes the flow unevaluable.
- The test's assertion is `assert!(call)`, `assert!(!call)`, `assert_eq!`/
  `assert_ne!` between the call (optionally with `.is_empty()` or `.len()`) and
  a literal, with the call's arguments literals. A non-literal expected value
  (the constant itself, a value computed from it, a binding) makes it
  unevaluable.
- A test passes with an initializer when every one of its evaluated assertions
  holds with it. A test that passes with neither initializer is stale or
  misread; the flow is unevaluable rather than credited. That includes a test
  with one assertion for the old value and one for the new.
- A test may decide only when every assertion of it that calls a reader surely
  runs whenever the test does, under the admission RIPR-SPEC-0096 and
  RIPR-SPEC-0197 share.
- A test written for the new value (one that holds only with the new
  initializer) may decide only when, in addition:
  - the file before the diff had the same readers of the same constant: each
    reader spells the same apart from comments, whitespace and the attributes
    listed below, the constant and the readers stand in the same modules, no
    reader calls a macro that file defined under that name, and the rules on
    single declarations and attributes hold there too. The old initializer is
    read through the new reader, which no version had when both change
    (`n <= 12` to `n <= LIMIT` beside `LIMIT` 10 to 12);
  - no changed file outside the tests loses or alters a macro called `assert`,
    `assert_eq`, `assert_ne` or `format`, an import that gives an assertion
    macro's name or ends in `as format`, or a `#[macro_use]` module or crate
    that may have brought such a macro: the test may have held by it. The
    same goes for a new file of such a module that was there before;
  - the names the test reaches the reader by led to it before the diff too.
    Otherwise another function may have answered the test before
    (`pub use self::tw::scale;` to `pub use self::rates::scale;`). When a
    changed file outside the tests drops or alters an import, a module, a macro
    call at item level or an item of a relevant name, or adds one of a relevant
    name or beside a glob import, the project is put back as it was before the
    diff, with today's tests and doc examples in it, and the rule of the next
    bullet is asked there again. An import of the standard library does not
    count (unless the workspace has a module of that name), and one of a capitalised name only when that name is relevant. A file
    is one of tests when a test-only `mod` mounts it, when it or a file that mounts it opens with
    `#![cfg(test)]`, when it stands in `tests/`
    or when the manifest declares it a test target, whatever its name. The
    answer is no when the old project cannot be put back or has no place for the
    test, when no test-only module holds the test and a relevant import or a
    glob import changed in a module that does, when the old project holds a second item of the name that the
    rule cannot rule out, and when the old spelling of an import is one that the
    rule does not follow. A change in `Cargo.toml`, a `cfg` that a
    `cfg_attr` adds to a `mod`, a deleted file and the old
    place of a renamed file are not seen. Files that the run leaves out
    (`--path`, `--exclude`, a `.gitattributes` mark) are read for this question
    all the same. The answer is no beside a submodule or symlink change, a
    Rust file shown as binary and a section the parser did not read;
  - each such call reaches that reader rather than another item of its name,
    under the RIPR-SPEC-0197 free-call rule. A glob re-export
    or a call through a module path (`m::f(2)`) counts only under that
    spec's "Followed names" conditions, and a test they refuse stays unread;
  - the constant and its readers carry no attribute but `allow`, `deny`, `doc`,
    `expect`, `inline` and `must_use`, no module around them and no file carries
    a `cfg`, and no `const _` item of the file names the constant;
  - nothing else in the test names the constant, inline format arguments
    included, or a reader. A plain `use` does not count.
- A test refused by these rules is left out: another test may still decide, but
  no gap is reported. A test that holds with both initializers and names the
  constant in a way not evaluated is left out too.
- A test's direct check of the constant (`assert_eq!(LIMIT, 10)`) counts when
  deciding which initializer the test passes with, but is not evidence itself.
  One that does arithmetic on the constant (`LIMIT - 11`) may overflow in its
  type and is not evaluated; a test written for the new value then earns nothing.
  A check of another constant of that name says nothing: one that the test's
  own module declares with a literal, when the test names no path to the
  changed one and imports nothing itself. A plain string that spells `{LIMIT}`
  in an assertion does not name the constant.
- A test whose assertion does arithmetic on a reader's result, which could
  overflow in the result's type, is left out in the same way, with all that its
  other assertions show.
- Integer arithmetic stays inside the declared type and `i64`, and arithmetic
  on a `len()` stays at zero or above; an overflow,
  underflow or division by zero makes the flow unevaluable.
- Each comparison in the assertion has a literal-only side written in the test.
  `assert_eq!(read(), read())`, an expected value naming the constant, or a
  comparison between two calls moves with the edit and pins nothing.
- The reader must be the only function of its name in the file and must not be
  behind a `cfg` attribute.
- The declaration and every reader sit in the same module scope of the file
  (the same chain of inline `mod` blocks, no enclosing function or `impl`
  block). A same-spelled constant imported into another module cannot be told
  from the edited one by name, so a reader there is not evaluated.

Limits of the reading:

- It assumes the rest of the test passes. A test that fails with both values for
  a reason ripr does not evaluate (another function's assertion, a constant or
  function derived from the changed one, the constant under another name
  or a path, arithmetic on it, a check of it with a message, in `debug_assert!`
  or through `matches!`, an `unwrap`) can still be credited.
- It assumes both values build. `[T; LIMIT]`, or a constant computed from the
  changed one, may stop the build with the other value.
- A test written for the old value is not asked whether its call reaches the
  reader.
- A `process::exit` in a module the test calls, an attribute macro on a module,
  an `include!` in the test file and a crate's own `format!` macro (unless the
  changed file defined it under that name) are not seen.
- An associated constant is credited only by a test written for the old value,
  and its type is known by name only.

Outcomes, over every related test that calls a reader:

| Evaluation | Class |
| --- | --- |
| Some test passes with exactly one of the two initializers, whether it was written for the old value or for the new one (#21255) | `exposed` (credited); the test discriminates the changed value |
| Every related test is evaluated and every assertion holds on both | `weakly_exposed` (gap); the tests reach the reader and cannot tell the values apart |
| A value-keeping rewrite | decided by the neighbour rule below |
| Anything else, also beside a test that would be credited: a test, assertion or reader that is unevaluable, no related test calls a reader | unchanged: `static_unknown` with reach `weak` |

A rewrite that keeps the value (`10` to `5 + 5`) has no old/new pair, so it is
asked the mutation question instead: the integer constant is evaluated one
below and one above its value (neighbours its declared type admits). It is
`exposed` only when every neighbour makes some assertion, in any related
test, that holds on the current value fail (each neighbour's breaking
assertion is cited); if any neighbour goes unnoticed, or the constant is not an
integer, it keeps its abstention. A rewrite is never reported as a gap here:
the neighbours are a sample of the wrong values, not all of them.

The first implementation slice after this spec should target only the
same-file direct-reader row; the slice after it targets only `opaque_config_lookup`. Generated output, macro output, dynamic dispatch,
and unsupported cross-file flow must stay named static limitations unless a
later spec or fixture PR selects one of those rows explicitly.

Before the `opaque_config_lookup` analyzer slice, its fixture and benchmark PR
must add:

- a positive `opaque_config_lookup` case with a directly supported lookup shape;
- a must-not-claim `opaque_config_lookup` case where helper or registry naming
  alone is insufficient;
- limitation cases for generated config/schema output, macro output, dynamic
  dispatch, and unsupported cross-file flow;
- an internal-policy/config metadata guard proving metadata alone remains
  `internal_only` / `no_action_internal`;
- expected audit signals for `opaque_config_lookup`,
  `macro_generated_config_output`, `dynamic_config_dispatch`, and
  `config_policy_flow_unknown`.

The analyzer implementation PR must record before/after audit or scorecard
movement:

- `opaque_config_lookup` decreases only for the supported fixture-backed lookup
  shape;
- `config_policy_static_limitations` decreases only when the selected case moves
  to `already_observed`, `actionable`, or `internal_only`;
- `config_policy_repair_route_coverage` and
  `config_policy_verify_command_coverage` do not regress;
- generated, macro, dynamic-dispatch, and unsupported cross-file examples remain
  named limitations with repair routes;
- internal metadata does not become user test debt.

If those deltas cannot be shown, the implementation must keep the cases in
`static_limitation` and report the missing proof instead of widening the
supported scope.

#### Returned-reader retarget (#11400)

The retarget is decided when the diff probes are built, before any finding
is classified. A retargeted constant has no declaration probe left, so the
value-flow evaluation above never sees it. The retarget is therefore limited
to readers whose returned value changes whenever the constant does, for every
input. For those readers an exact check of the return is a check of the
constant. Every other reader shape keeps the declaration probe, and the
evaluation decides it as before. That includes a bare `N` return: a literal
pin such as `assert_eq!(n(), 10)` on `fn n() -> u32 { N }`, with `N` changed
from 10 to 11, is still decided by the evaluation and reads `exposed`.

A changed `const` is described as the change to its readers' returned values
only when all of these hold:

- the changed line declares a `const` (never a `static`); a removed
  declaration of the same name pairs with it; the pair has the same type; and
  the two initializers evaluate to different values. A visibility-only edit,
  a rewrite to the same value (`10` to `5 + 5`), a type-only edit or a value
  that cannot be evaluated is not a changed value;
- the declaration line holds no `{` or `}`; the file declares the name
  exactly once, directly in a module (not in an `impl` or trait); no `use`
  anywhere in the file imports an item spelled like it or a `format`; no
  inline module chain is opened twice (`#[cfg]` alternatives);
- over the raw text (comments, strings, doc comments and macro bodies
  included) of every `.rs` file under the root, the name as a whole word
  occurs exactly twice: once on the declaration and once in the reader's
  returned `format!`. The walk skips only the root's own `.git` and
  `target` directories, so `fixtures`, `tests/fixtures` and a nested
  `src/target/` module directory are read. Each Cargo manifest encountered
  must be readable and parseable. Each explicitly named target source or
  build script must be among the Rust files the walk read. A missing target
  keeps the changed declaration unknown. Any other occurrence refuses: a
  test, a test helper, a doc test written in the file, a `use .. as` alias,
  a path-qualified read (`crate::fx::BANNER`), a copy into another constant,
  a macro body or a comment. Such a mention may carry the constant's value
  into a test's expected side (`assert_eq!(banner_line(), format!("[{BANNER}]"))`
  tracks the edit), which only the value-flow evaluation on the declaration
  judges. The rule does not depend on where tests live, so an alias cannot
  dodge it;
- the same scan refuses, structurally and on the raw text, when any file
  could bring in text it does not read or build a name it cannot see: the
  whole words `include`, `include_str`, `include_bytes` or `paste` anywhere
  (no `!` needed, so a renaming `use std::include as inc;` or
  `use paste::paste as p;` refuses), any other `include`-prefixed macro, a
  `path` attribute in any spacing (`#[path`, `# [ path`), or any `cfg_attr`
  in a file that also says `mod`. It also refuses when any file defines
  `macro_rules! format`;
- the same scan refuses when any directory entry is neither a directory nor
  a regular file (the walk does not follow links, so any symlink refuses,
  even one to a harmless file), when a Rust file is unreadable or not UTF-8,
  or past 200,000 directory entries, 20,000 Rust files or a 4 MiB Rust file.
  It runs only after every cheaper guard has passed, once per surviving
  changed constant;
- there is exactly one reader in the file, defined once in the workspace
  text. Across the whole scanned workspace its name may otherwise appear in
  at most one call and at most one line that is exactly one plain `use ..;`
  with no `as`. That one call must sit inside a `#[test]` function and
  inside no macro invocation except `assert!`, `assert_eq!`, `assert_ne!`
  and their `debug_` forms. A second call anywhere refuses. That stops the
  common routes by which a test keeps the reader's own output as its
  expected side (`let expected = banner_line(); assert_eq!(banner_line(), expected);`),
  but not every one: `let a = banner_line(); let e = a.clone(); assert_eq!(a, e);`
  calls the reader once, and the test-oracle grading, not this rule, judges
  such a self-comparison.
  A call from production code or from a test helper that is not a `#[test]`
  function (`fn expected() -> String { fx::banner_line() }`), a call inside
  another macro (`wrap! { #[test] fn .. }`, whose expansion is unknown), a
  mention as a value (`const X: fn() -> String = banner_line;`), a mention
  in a comment or string, and any mention in a file that defines a
  `macro_rules!` (which can turn `#[test]`-spelled text into an ordinary
  function) refuse. This rule reads the same raw scan as the name rule,
  never an index, so `ripr check` in any mode (including `--mode instant`
  and `--no-unchanged-tests`, whose index holds only changed files and
  their parent modules) and `ripr repair` reach the same decision. Repair
  indexes only the declaring files: each guard reads the declaring file's
  own facts. A function's composed test-only role comes from the other
  indexed files, so repair can name a returned line that check would not
  (a reader check sees as test-only). That is harmless, because the repair
  inventory drops test-only owners, so neither command starts there;
- shadowing and other-path reads are not reads. The reader sits in the
  declaration's own module, no module line leaves its `{` to a later line, and
  no code outside a function reads the name (another constant's initializer,
  a compile-time `assert!`, an array length);
- each reader's whole body is one one-line returned value (a tail expression
  or a single `return`): no branch, binding, closure, async block or second
  return. None of those lines is itself changed, and the returned value is
  one `format!` whose only reads of the constant are plain `{NAME}` inline
  arguments, with no named argument and no other argument naming it. A bare
  name or conversion return is left to the evaluation. A comparison
  (`x > LIMIT`), arithmetic, a format spec or any other use can hide the
  change for some input.

Any failure keeps the declaration's `static_unknown` probe, with no repair
start. `ripr repair` scopes to the same returned lines and expressions by
running the same probe pipeline over the change, and both commands read
the same raw-text scan of the same workspace file list, so they offer the
same start or neither does.

Known limits: the scan reads spelling, not expansion, so some routes stay
outside it. A `macro_rules!` in another file can shadow `assert!` or
`assert_eq!` around the one allowed call. A proc macro other than `paste`
can build the constant's or the reader's name from pieces. A `cfg_attr` in
one file can pass tokens to a module declared in another. An external crate
can re-export `include!` under a name that is not one of the refused words.
An attribute proc macro, or a shadowed `#[test]`, can turn a `#[test]`
function into something else. A template engine or build script can call
the reader from a file that is not `.rs`. None of these is detected; each
would need expansion or build knowledge that a static reading does not
have.

Known missed advisory: the scan over-refuses on purpose. A constant that a
test, a doc comment or any other file mentions, even harmlessly, keeps the
declaration's unknown answer with no start. So does a reader called twice
(even by two loose tests), called inside a non-`assert!` macro or a
`#[tokio::test]`-style test, named in a doc comment, or mentioned in a file
with any `macro_rules!`; any symlink in the tree; any `cfg_attr` in a file
that declares a module; and any file that says `include` or `paste`. A
returned value that a
test checks exactly is reported as checked; a weak check gets the ordinary
return-value repair.

#### Associated-constant extension (selected by `shape-assoc-const-value`)

The value-flow evaluation above refuses a constant declared more than once in
the file, which excludes an associated constant (`impl Limits for Small { const
MAX: u32 = 10; }`) read through `Self::MAX` in a trait default method. This
extension admits exactly that shape and nothing wider. It reuses the same
evaluator, outcomes and neighbour rule; only the binding step and two grammar
terms change.

Binding. The edited line is a single-line `const NAME: T = expr;` directly
inside one `impl Trait for Type { ... }` block (no generics on the impl, no
`cfg`) at the module scope of the file. `Trait` is declared in the same file
and declares `NAME` as a required constant (no default value). The reader is a
provided function of `Trait` with no `self` receiver, whose body is evaluable
and reads `Self::NAME`; `Self` is bound to `Type`. A related test calls it as
`Type::reader(..)` or `<Type as Trait>::reader(..)` with literal arguments.
The edit is evaluated only through a call that names `Type`.

Grammar additions. `Self::NAME` is the constant. `if cond { a } else { b }`
(including `else if` chains) is evaluable when the condition and every branch
are evaluable single expressions; an `if` without `else`, `match`, `let`,
loops and early `return` stay unevaluable.

Must-not-claim (authored first; each keeps its prior state, `static_unknown`
with reach `weak`):

- another `impl Trait for Other` also defines `NAME` and the test calls
  `Other::reader`, so the edited impl is not what the test reads;
- the test calls the reader through a generic parameter (`T::reader`), a trait
  object or an unqualified path, so `Self` is not statically `Type`;
- the trait gives `NAME` a default value and the edited impl is not the only
  definition the call can reach;
- the impl block is generic, `cfg`-gated, or nested inside a function;
- the reader function is overridden inside the edited `impl`, so the default
  body is not the code that runs;
- a branch or the `if` condition is unevaluable (a call, lookup or `match`);
- the expected value in the test is `Type::NAME` or computed from it.

Positive: the `shape-assoc-const-value` rewrite (`10` to `5 + 5`, test pins
`clamp(50)` to `10` and `clamp(5)` to `5`) is `exposed`, because both neighbours
(9 and 11) flip the first assertion. A changed value (`10` to `20`) with the
same tests is `exposed`; the same value change under tests that never reach a
clamped input is `weakly_exposed`.

Delivery order: this amendment, then the authored negatives with the existing
positive left at its current accepted verdict, then the analyzer slice, which
removes `shape-assoc-const-value` from `missed-credit.toml`.

## Required Evidence

An implemented config/policy evidence item must carry enough evidence for
downstream consumers to render one action, no-action, or limitation state:

- `evidence_class = "config_or_policy_constant"`;
- stable owner or constant name when available;
- constant role;
- source kind, such as `const_decl`, `static_item`, `enum_variant`,
  `schema_field`, or `literal`;
- visibility classification and reason;
- observer or discriminator shape when available;
- related test or observer candidate when known;
- `gap_state` and actionability;
- repair kind, target test type, assertion/output observer shape, and verify
  command when actionable and known;
- canonical identity, group size, primary anchor, and grouping reason;
- raw findings or raw spans that contributed to the item;
- named static limitation category and repair route for unknowns;
- confidence basis: `fixture_backed`, `calibrated`, `static_only`, or
  `unknown`;
- must-not-claim guard coverage in fixtures or benchmark cases.

The additive `evidence_record` shape must remain compatible with existing
consumers. If an implementation PR adds public fields, it must update
RIPR-SPEC-0021 and output schema docs in the same slice.

## Inputs

Config/policy evidence may use:

- diff hunks and changed Rust syntax facts;
- constants, statics, enum-like values, and literal spans;
- local references and owner facts;
- supported report/config/schema renderer facts;
- supported validation or routing behavior facts;
- existing related-test and oracle facts;
- existing snapshot, golden, report, schema, or config-output fixtures;
- benchmark metadata for supported internal-only and limitation cases.

Unsupported or ambiguous inputs must produce `unknown` visibility, observer, or
role states instead of stronger claims.

## Outputs

The expected evidence-record subset for an internal-only policy constant is:

```json
{
  "evidence_class": "config_or_policy_constant",
  "canonical_gap_id": "config_or_policy_constant::INTERNAL_POLICY_LABEL",
  "canonical_gap_group_size": 2,
  "canonical_gap_reason": "declaration_and_literal_same_text_constant",
  "gap_state": "internal_only",
  "actionability": "no_action_internal",
  "config_policy": {
    "constant": "INTERNAL_POLICY_LABEL",
    "role": "internal_policy_metadata",
    "source_kind": "const_decl",
    "visibility": "internal_only",
    "observer": "none",
    "repair_kind": "no_action",
    "target_test_type": "none",
    "suggested_assertion": "No user-facing assertion is recommended for this internal policy constant."
  },
  "raw_findings": [
    {
      "line": 12,
      "kind": "exposed"
    },
    {
      "line": 13,
      "kind": "static_unknown"
    }
  ]
}
```

The expected evidence-record subset for a visible unobserved config label is:

```json
{
  "evidence_class": "config_or_policy_constant",
  "canonical_gap_id": "config_or_policy_constant::REPORT_POLICY_LABEL",
  "gap_state": "actionable",
  "actionability": "add_output_observer",
  "recommended_repair": "Add or update a report, schema, config-output, snapshot, or golden observer for REPORT_POLICY_LABEL.",
  "config_policy": {
    "constant": "REPORT_POLICY_LABEL",
    "role": "rendered_policy_label",
    "visibility": "user_visible",
    "observer": "none",
    "repair_kind": "output_observer",
    "target_test_type": "report_render_or_golden"
  }
}
```

When visibility is unknown, the record should use
`config_policy_flow_unknown` or a more specific limitation category and must
not create a headline user test gap.

## Non-Goals

- No analyzer behavior changes in this spec PR.
- No fixture implementation in this spec PR.
- No PR or CI annotation rendering changes.
- No inline PR comment publishing.
- No LSP or editor polish.
- No gate-policy changes or default blocking.
- No generated tests.
- No automatic source edits.
- No provider or model calls.
- No mutation execution.
- No score redefinition or public badge redefinition.
- No broad analyzer stability claim.
- No overclaiming user visibility from constant names, helper names, macros,
  registries, generated output, or lexical test mentions.

## Acceptance Examples

1. Internal allowlist or policy metadata. Given a changed constant used only
   by an internal allowlist, proof-lane map, policy metadata table, or fixture
   label, RIPR emits one canonical `config_or_policy_constant` item with
   `gap_state = "internal_only"` and actionability `no_action_internal`. RIPR
   preserves raw findings as support and does not create user test debt.
2. Rendered report/config label without observer. Given a changed
   policy/config label that flows to a supported report, schema, config-output,
   table, snapshot, or golden output path with no observer, RIPR emits one
   actionable canonical item with actionability `add_output_observer`. The
   recommended repair names the most specific observer class known.
3. Rendered label already observed. Given a changed policy/config label and a
   supported golden, snapshot, report-render, schema-render, or config-output
   test observing it, RIPR emits an `already_observed` item. No new RIPR repair
   action is recommended.
4. Behavior selector without discriminator. Given a changed threshold, routing
   constant, or validation selector that reaches user-visible behavior but no
   related test observes the selected behavior, RIPR emits one actionable
   canonical item with actionability `add_behavior_discriminator`. The repair
   names the missing discriminator or target assertion shape when known.
5. [abstain] Opaque config lookup. Given a changed constant whose flow passes through an
   unsupported helper, registry, macro, generated output, dynamic dispatch, or
   untraceable cross-file formatting, RIPR emits a static limitation. The
   limitation category is `config_policy_flow_unknown`,
   `opaque_config_lookup`, `macro_generated_config_output`, or
   `dynamic_config_dispatch`. RIPR does not infer output visibility or
   recommend mutation execution as the first action.
6. Unrelated constant. Given a changed constant that has no supported config,
   policy, output, schema, validation, or behavior-selector shape, RIPR does
   not create a config/policy user action from the constant alone.

## Test Mapping

- `crates/ripr/src/output/json/finding_alignment/tests.rs::internal_policy_metadata_is_no_action`
- `crates/ripr/src/output/json/finding_alignment/tests.rs::rendered_policy_label_without_observer_is_actionable`
- `crates/ripr/src/output/json/finding_alignment/tests.rs::behavior_selector_without_discriminator_is_actionable`
- `crates/ripr/src/output/json/finding_alignment/tests.rs::behavior_selector_with_discriminator_is_already_observed`

The original coverage plan called for the following checks.

- benchmark cases for internal policy metadata and allowlist constants;
- benchmark cases for visible report/config/schema labels without observers;
- benchmark cases for visible labels with snapshot, golden, report, schema, or
  config-output observers;
- benchmark cases for behavior selectors with and without discriminators;
- benchmark cases for opaque helpers, generated output, dynamic dispatch, and
  untraceable cross-file formatting limitations;
- grouping tests for declaration plus literal, same-line duplicates,
  line-movement identity, and non-collision across owners;
- evidence-record contract tests for role, visibility, observer,
  actionability, grouping, primary anchor, raw findings, static limitations,
  repair routes, and verify command coverage;
- scorecard and audit tests for `config_or_policy_constant` alignment coverage;
- must-not-claim tests proving policy metadata alone is not user test debt;
- dogfood receipts that record internal metadata, rendered label, behavior
  selector, observed schema or behavior, and flow-unknown examples from real
  RIPR PR work.

This spec PR does not add analyzer behavior, public output fields, or fixture
data.

## Implementation Mapping

Planned Lane 1 slices:

- `docs/spec-config-policy-constant-evidence` defines this contract.
- `fixtures/config-policy-constant-alignment-benchmark` pins positive,
  negative, limitation, and must-not-claim cases before analyzer changes.
- `analysis/config-policy-constant-fields` adds additive evidence-record fields
  only after fixtures define the expected shape.
- `analysis/config-policy-constant-grouping` groups raw findings for the same
  constant without merging unrelated owners or classes.
- `analysis/config-policy-constant-visibility` classifies supported
  user-visible, internal-only, already-observed, and static-limitation states.
- `analysis/config-policy-constant-actionability` adds concrete repair kinds,
  target test types, assertion/output observer shapes, top-level repair routes,
  and verify commands.
- `report/config-policy-alignment-quality` carries class-specific counts into
  audit, scorecard, and trend reports.
- `dogfood/finding-alignment-examples` records checked config/policy examples
  under `fixtures/finding-alignment-dogfood/` without changing downstream
  rendering, gates, scores, source edits, generated tests, providers, or
  mutation execution.

Implementation must preserve the Lane 1 boundary: evidence truth changes are in
scope, projection rendering changes are not.

## Metrics

Config/policy scorecard and trend work should expose:

- `config_policy_constant_total`;
- `config_policy_user_visible`;
- `config_policy_observed`;
- `config_policy_unobserved`;
- `config_policy_internal_only`;
- `config_policy_flow_unknown`;
- `config_policy_observer_unknown`;
- `config_policy_duplicate_groups`;
- `config_policy_actionable_output_observer`;
- `config_policy_actionable_behavior_discriminator`;
- `config_policy_no_action`;
- `config_policy_static_limitations`;
- `config_policy_repair_route_coverage`;
- `config_policy_verify_command_coverage`.
