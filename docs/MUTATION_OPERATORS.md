# Mutation operators ripr models

If you use cargo-mutants, mutmut or Stryker, you think in mutation operators:
"flip `<` to `<=`", "delete this match arm", "replace the body with `false`".
ripr does not generate mutants. It reads your diff and asks whether a test
appears to notice the change. So the useful question is: **when your diff
makes a change of a given kind, does ripr tell a test that pins it apart from
one that doesn't?**

This page answers that per operator and per language, from measured runs. It
is static evidence about ripr's own analysis, not a claim about runtime kill
rates. For that, see [Proof and limits](PUBLIC_PROOF.md).

## How it was measured

Each row is one canonical edit, written in Rust, Python and TypeScript where
the language has it. Each edit was committed on top of a base and run through
`ripr check --base HEAD~1 --format json` twice:

- **pinning test**: an exact assertion at an input where the old and new code
  differ, so the test would fail on the base (`assert_eq!(f(10), true)`);
- **reaching test**: the same call with nothing asserted about the result.

Verdicts:

- **yes**: the pinning test reads `exposed` and the reaching test does not.
  ripr models this operator. The matrix does not also run an exact assertion
  at an input where old and new agree, so "yes" does not show that ripr
  withholds `exposed` there. [#14840](https://github.com/EffortlessMetrics/ripr-swarm/issues/14840)
  tracks Rust cases where it does not.
- **partial**: ripr gives the change a specific probe, but does not reach
  `exposed` for the pinning test, or also reads the reaching test as `exposed`.
- **unknown**: only `static_unknown`, `infection_unknown` or
  `propagation_unknown`. ripr says it cannot tell. That is honest, but it is
  not help.
- **false gap**: `no_static_path` although the test calls the changed code.

Measured 2026-11-15 on main `60114de3`; the two Rust unary rows were
re-measured 2026-11-16 with the #14815 change, and the Rust forced-condition
row was re-measured 2026-11-20 with the #14816 change. The TypeScript
module-constant and default-parameter rows were re-measured 2026-12-24 on main
`b0f68c80`.
Python tests import names explicitly (`from fx.core import f`). ripr's probe
family is in parentheses.

## Matrix

| Operator (example edit) | cargo-mutants | mutmut | Stryker | Rust | Python | TypeScript |
| --- | --- | --- | --- | --- | --- | --- |
| Relational boundary (`x > 10` → `x >= 10`) | none¹ | `>` ↔ `>=` | EqualityOperator | yes (predicate) | yes (predicate) | yes (predicate) |
| Relational flip (`x < 10` → `x > 10`) | BinaryOperator | none⁶ | EqualityOperator (`<` → `>=`) | yes (return_value) | yes (predicate) | partial (predicate) |
| Equality (`==` → `!=`) | BinaryOperator | `==` ↔ `!=` | EqualityOperator | yes (predicate) | yes (return_value) | yes (return_value) |
| Logical (`&&` → `\|\|`) | BinaryOperator | `and` ↔ `or` | LogicalOperator | unknown | yes (return_value) | yes (return_value) |
| Negation removed (`!a` → `a`) | UnaryOperator | remove `not` | BooleanLiteral | yes² (return_value) | yes (return_value) | yes (return_value) |
| Membership (`in` → `not in`) | n/a | `in` ↔ `not in` | n/a | n/a | yes (return_value) | n/a |
| Arithmetic in the returned expression (`a + b` → `a - b`) | BinaryOperator | `+` ↔ `-` | ArithmeticOperator | yes (return_value) | yes (return_value) | yes (return_value) |
| Arithmetic in a local binding (`let y = a + b`) | BinaryOperator | `+` ↔ `-` | ArithmeticOperator | unknown | yes (return_value) | partial (return_value) |
| Compound assignment (`t += b` → `t -= b`) | BinaryOperator | `+=` ↔ `-=`, `+=` → `=` | AssignmentOperator | unknown | yes (predicate) | yes (return_value) |
| Update (`t++` → `t--`) | n/a | n/a | UpdateOperator | n/a | n/a | partial (predicate) |
| Unary minus removed (`-a` → `a`) | UnaryOperator | `-a` → `+a` | UnaryOperator (`-a` → `+a`) | yes² (return_value) | yes (return_value) | yes (return_value) |
| Bitwise (`a & b` → `a \| b`) | BinaryOperator | `&` ↔ `\|` | none | unknown² | yes (return_value) | yes (return_value) |
| Module constant (`LIMIT = 100` → `101`) | none | number +1 | none | unknown | unknown | unknown |
| Number literal in an expression (`x * 3` → `x * 4`) | none | number +1 | none | yes (return_value) | yes (return_value) | yes (return_value) |
| Boolean literal returned (`true` → `false`) | FnValue | `True` ↔ `False` | BooleanLiteral | yes⁸ (return_value) | yes (return_value) | yes (return_value) |
| String literal returned (`"hello"` → `""`) | FnValue | string mutation | StringLiteral | yes (return_value) | yes (return_value) | yes (return_value) |
| Default parameter value (`n=3` → `n=4`) | n/a | number +1 | none | n/a | yes (predicate) | yes (predicate) |
| Body replaced with a default value (`0`, `None`, `undefined`) | FnValue | none | BlockStatement | yes (return_value) | partial (return_value) | yes (return_value) |
| Collection emptied (`vec![1, 2]` → `vec![]`) | FnValue | none | ArrayDeclaration | yes⁸ (return_value) | yes (return_value) | yes (return_value) |
| Call statement deleted (`v.push(x + 1);` removed) | FnValue on the callee³ | none | BlockStatement³ | yes (call_deletion) | partial (side_effect) | yes (side_effect) |
| Method swapped (`min` → `max`) | none | none | MethodExpression | yes (return_value) | yes (return_value) | yes (return_value) |
| Call argument changed (`scale(x, 2)` → `scale(x, 3)`) | none | argument mutation | none | yes (return_value) | yes (return_value) | yes (return_value) |
| Condition forced true (`if x > 0` → `if true`) | none | none | ConditionalExpression | partial⁹ (predicate) | yes (predicate) | partial (predicate) |
| Ternary or `if` branch value (`else 2` → `else 3`) | none | number +1 | none | partial (predicate) | partial (predicate) | partial (predicate) |
| Guard clause deleted (`if x < 0 { return 0 }` removed) | none | none | ConditionalExpression | partial (return_value) | yes (return_value) | yes (return_value) |
| `break` → `continue` | none | `continue` → `break`, `break` → `return` | none | unknown | yes (predicate) | partial (predicate) |
| Loop bound (`0..n` → `0..=n`, `i < n` → `i <= n`) | none | none | EqualityOperator | unknown | yes (predicate) | partial (predicate) |
| Match arm deleted | MatchArm⁷ | `case` dropped | none | partial (match_arm) | yes (predicate) | yes (return_value) |
| Match arm value (`1 => 5` → `1 => 7`) | none | number +1 | none | yes (match_arm) | yes (return_value) | yes (return_value) |
| Match guard forced (`if n > 5` → `if true`) | MatchArmGuard | none | n/a | partial (match_arm) | yes (predicate) | n/a |
| Struct/object field value (`retries: 3` → `5`) | StructField⁴ | number +1 | ObjectLiteral | yes (field_construction) | yes (field_construction) | partial⁵ (field_construction) |
| Error variant (`Err(E::Empty)` → `Err(E::Long)`) | FnValue (error values) | none | none | yes (error_path) | yes (error_path) | yes (error_path) |
| Error path removed (`if x < 0 { return Err(..) }` removed) | none | none | ConditionalExpression | partial (error_path) | partial (error_path) | partial (error_path) |
| `?` replaced (`s.parse()?` → `.unwrap_or(0)`) | none | n/a | n/a | partial (error_path) | n/a | n/a |
| Optional chaining (`o.a?.b` → `o.a!.b`) | n/a | n/a | OptionalChaining | n/a | n/a | partial (return_value) |
| Regex (`/^a/` → `/a/`) | n/a | n/a | Regex | n/a | n/a | yes (return_value) |
| Nullish default (`x ?? 0` → `x ?? 1`, `x or 0`) | n/a | number +1 | LogicalOperator | n/a | yes (return_value) | yes (return_value) |

¹ cargo-mutants' BinaryOperator replaces `>` with `==` and `<` (the flip row).
It does not generate the `>=` boundary shift, which ripr does model.
² When the diff changes only the owner's whole one-line tail and that tail is
a parameter gaining or losing one `-` (signed integer) or `!` (`bool` or
integer). `-a` and `a` agree at `0`, so a pin at `f(0)` reads
`weakly_exposed`, and an argument ripr cannot fold to a literal (a local, a
loop row, a constant) stays `infection_unknown`. Any other unary tail, and a
returned bitwise expression over names (`a & b`), stays unknown
([#14815](https://github.com/EffortlessMetrics/ripr-swarm/issues/14815)).
³ Not a direct operator. cargo-mutants replaces the callee's body with `()`;
Stryker empties the whole block.
⁴ cargo-mutants only deletes fields of literals with a `..base`.
⁵ A test asserting only a sibling field also reads `exposed`
([#14814](https://github.com/EffortlessMetrics/ripr-swarm/issues/14814)).
⁶ mutmut only shifts comparison boundaries (`<` ↔ `<=`, `>` ↔ `>=`).
⁷ Only in a `match` that has a wildcard arm.
⁸ When the function's whole body is the constant on both sides of the diff
and the two constants fold to different values. A named, computed or
early-returned body on either side, or constants that fold equal (`false` →
`!true`), stays unknown
([#14852](https://github.com/EffortlessMetrics/ripr-swarm/issues/14852)).
⁹ When the diff changes only that one single-line `if` (or `else if`)
condition in a free function. ripr runs the old and new function on the
tests' literal calls: a pin at an input that took the other branch on the
old side gets credit for reaching the change, but still reads
`weakly_exposed`, because the predicate's assertion pairing (`reveal`) is not
confirmed for a literal condition. A pin only at inputs already on the forced
branch reads a weak infection. An argument ripr cannot fold, an `if let`, a
condition that spans lines, a line changed beyond its condition, or a name
another function may answer stays `infection_unknown`
([#14816](https://github.com/EffortlessMetrics/ripr-swarm/issues/14816)).

Operator names: cargo-mutants genres from its
[mutation patterns](https://mutants.rs/mutants.html); Stryker mutator names
from StrykerJS's
[supported mutators](https://stryker-mutator.io/docs/mutation-testing-elements/supported-mutators/). mutmut publishes no operator table, so its column is read from
the mutmut 3.3.1 source (`mutmut/node_mutation.py`).

## Totals

| | yes | partial | unknown | false gap | rows |
| --- | --- | --- | --- | --- | --- |
| Rust | 17 | 7 | 7 | 0 | 31 |
| Python | 28 | 4 | 1 | 0 | 33 |
| TypeScript | 23 | 10 | 1 | 0 | 34 |

## Where ripr falls short, by language

**Rust.** Arithmetic in a local binding and local compound assignment read
`static_unknown`. These are among cargo-mutants' most common mutants
([#6485](https://github.com/EffortlessMetrics/ripr-swarm/issues/6485),
[#10412](https://github.com/EffortlessMetrics/ripr-swarm/issues/10412),
[#12770](https://github.com/EffortlessMetrics/ripr-swarm/issues/12770)).
Loop range bounds ([#11972](https://github.com/EffortlessMetrics/ripr-swarm/issues/11972))
and `break`/`continue`
([#14816](https://github.com/EffortlessMetrics/ripr-swarm/issues/14816)) are also
unknown, as are module constants, a returned `a && b` flipped to `a || b`, and
bitwise edits on a returned name. Unary `-`/`!` edits are read only on a
one-line whole-body tail (#14815).
A condition forced to `true`/`false` gets credit for reaching the change only
when its single-line `if` condition is the owner's sole edit, and an exact
pin there still reads `weakly_exposed` (#14816).

**Python.** A changed module constant read in the same file usually reads
`static_unknown` with the `missing_import_graph` limit, even when a test pins
the result of the function that reads it, as long as no test asserts on the
constant itself
([#12950](https://github.com/EffortlessMetrics/ripr-swarm/issues/12950)). A
numeric constant imported from another module reads `no_static_path`.
A constant can read `exposed` when it sits in the same file as a function that
returns it directly, and a bare `assert` compares the call with a literal. A
number can also be returned in a sum or product (`return a + LIMIT`), and its
literal must be the result before the change. The same pin
through `self.assertEqual` or a local variable stays `static_unknown`, and so
does a constant read in a condition, in `min(...)`, or through a local before the
return. A deleted call statement and a body replaced with `None` stay
`weakly_exposed` even under a test that pins them.

**TypeScript.** A changed module constant read by a function in the same file
reads `static_unknown` under a test that pins that function's result without
referring to the constant, although a test that only calls the function can read
`weakly_exposed`. A constant imported from another module reads
`no_static_path`, even under a pin, when no test refers to the constant itself
([#12950](https://github.com/EffortlessMetrics/ripr-swarm/issues/12950)). The
default-parameter `yes` is for a plain function that returns a value built from
the parameter: on a class method it can read `infection_unknown`, and a
destructured default or one used in an `if` condition can stay `weakly_exposed`
under a pin. Relational
flips, ternaries, loop bounds, `break`/`continue`, `++`/`--`, forced
conditions, arithmetic in a local binding and optional chaining stay
`weakly_exposed` under a pinning test
([#11034](https://github.com/EffortlessMetrics/ripr-swarm/issues/11034),
[#9874](https://github.com/EffortlessMetrics/ripr-swarm/issues/9874)).

**All three.** Deleting an error guard (`if x < 0 { return Err(..) }`) stays
partial, and so do branch-value changes in ternaries.

## What this does not cover

- One canonical edit per row, in a one-function project. Real code has
  helpers, traits, fixtures and macros; see the
  [verdict corpus](PUBLIC_PROOF.md) for those.
- Whether a mutant is caught at runtime. ripr's verdicts are static. Use
  cargo-mutants, mutmut or Stryker for runtime truth, and
  `cargo xtask mutation-spot-check` for measured agreement.
- Perl. Its probes come from an external emitter, not from ripr's own syntax
  reading.

See also: [Coming from cargo-mutants](FROM_CARGO_MUTANTS.md).
