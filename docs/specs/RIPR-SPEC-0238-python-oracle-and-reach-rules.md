# RIPR-SPEC-0238: Python oracle and reach rules

Status: proposed

Owner: product / analysis

Created: 2026-10-04

Linked proposal:

- [RIPR-PROP-0001: Multi-Language Adapter Preview](../proposals/RIPR-PROP-0001-multi-language-adapter-preview.md)

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #1290 (changed-element, f-string and error-path gates, cited in code)
- #4567 (owner call through a module and result locals)
- #4765 (same-class transitive reach, RIPR-SPEC-0201)
- #6603 (mutation evidence for rules 12 to 14, from the #6597 corpus)
- #6599, #6600, #6601 (false actionable, false `exposed` and Hypothesis
  fixture verdicts in the #6597 corpus; rules 15 to 19)
- #10936 (numpy.testing and assertpy equality helpers; rule 28, example 10)
- #6733 (a removed term that is zero at every asserted input; rule 20)
- #9185 (a message-only change under a literal pattern that fits both
  messages; rule 2)
- #17016 (a stale literal pattern beside an unchanged sibling raise that
  carries the same old message; rule 2)
- #7586 (a mock passed for a called parameter, and the wrapped-argument
  gate; rule 17, example 9)
- #14803 (async test styles: `IsolatedAsyncioTestCase`, `asyncSetUp`,
  awaited result locals and `pytest_asyncio` literal fixtures; L8 and
  sink alignment)

Linked PRs:

- #6750 (rules 15 to 19)

Support-tier impact:

- No tier change. Python stays preview under RIPR-SPEC-0028 and
  [support tiers](../status/SUPPORT_TIERS.md).
- Most rule changes remove credit: a tautology, a trivial `match=` regex,
  a substring dict or list match, and a method owner's class token stop
  crediting `exposed`; a fluent `assert_that(...)` chain moves a finding
  from `weakly_exposed` to `static_unknown`; a rival import stops routing a
  repair card to a test of another function.
- Rules 4 and 11 read every gate on the one assertion that credits. Today
  each gate is a separate "any strong test" check, so owner identity can
  come from one assertion and the whole-collection or f-string gate from
  another. Such a split finding moves from `exposed` to `weakly_exposed`
  (examples 31 and 32).
- Rule 8 (token-shaped detection) also adds limits that today's
  substrings miss: `lambda: 0` (no space after `lambda`) and a spaced call
  such as `getattr (o, n)` or `type (x)` now give `static_unknown`. Those
  findings move from their ladder class to `static_unknown`.
- Three rule changes can move a finding to a stronger class. Each restores
  a reading RIPR-SPEC-0028 already promises. Rule 4 (an owner-observing
  strong assertion credits whatever its position) follows the 0028
  revealability rule ("credited as discriminating ... only when its
  assertion observes the changed sink"). Rule 6 (the error-path gate reads
  each assertion, not the last-ranked kind) follows the 0028 Required
  Evidence line that `pytest.raises(..., match=...)` and
  `self.assertRaisesRegex(...)` are exact exception observers. Rule 8
  follows the 0028 statement that a `static_limit_kind` is emitted "when
  syntax-first analysis cannot classify"; a substring false positive such
  as `content_type(` is not such a case.
- Rules 12 to 14 add credit that no earlier spec promised. Each rests on
  runtime evidence instead: in the Python verdict corpus (#6597, #6603)
  the test shape of examples 8, 20 and 21 fails on a non-equivalent
  mutant of its owner, so today's `weakly_exposed` is a false actionable
  verdict there. Those findings move to `exposed`.
- Rule 28 adds credit that no earlier spec promised, and only where the
  test file proves the helper is numpy's or assertpy's. A numpy.testing
  `assert_array_equal` / `assert_equal` or an assertpy
  `assert_that(..).is_equal_to(..)` call that fails exactly when its two
  operands differ moves from `static_unknown` to the class the equivalent
  `assert a == b` reads (example 10, #10936). Every unproven name keeps
  `static_unknown`.
- Rules 15 to 19 (amended 2026-10-05) come from the same corpus (#6599,
  #6600, #6601). Rules 15, 16, 17 and 19 add credit where the corpus
  case's test fails on a non-equivalent mutant of its owner, so the
  uncredited `weakly_exposed` is a false actionable verdict: an `and`
  chain of exact comparisons, a boundary written as a constant plus or
  minus an integer, an assertion on the stream, file, mock call or field
  the changed line writes, and a Hypothesis `@example` row. Rules 18 and
  19 remove credit: an expected value computed through the changed owner,
  and a property test whose generated inputs carry the boundary.
- Rule 20 (2026-10-12, #6733) removes credit: a removed or added call term
  that every strong related call evaluates to `0` moves from `exposed` to
  `weakly_exposed`, as an unactivated boundary does.

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` and
  `.ripr/traceability.toml`.
- No schema version bump. No new oracle kind, strength, relation,
  `static_limit_kind` or `oracle_alignment` value. Rule 17 adds one
  `alignment_reason` token, `strong_oracle_observes_changed_effect_channel`
  (`direct`); RIPR-SPEC-0028 lists it.

## Problem

The Python adapter decides each related test's oracle kind and strength,
how a test reaches an owner, which static limit fires, and the final class.
RIPR-SPEC-0028 states the vocabulary, but most of the precedence lives only
in code, and three of its oracle lines contradict the code. Several rules
are order-dependent or substring-based, and both over-credit and
under-credit.

Measured on main bcb0be576 by calling the production `extract_tests`,
`related_test_candidates` and `classify_change_with_old` from a probe test
in a scratch copy; the probe scripts were not committed. The owner is
`src/subject.py`, `def parse(text): return int(text) + 1` changed from
`return int(text)`, unless the row says otherwise. Tests import `parse` from
`src.subject`.

| Test snippet | Today: kind / strength, class | What it pins |
| --- | --- | --- |
| `assert parse('1') == parse('1')` | `exact_value` / strong, `exposed` | nothing; both sides run the same code |
| `assert parse('1') == 2` then `assert other == 3` | `exact_value` / strong, `weakly_exposed` (orthogonal) | the owner result exactly |
| the same two asserts in reverse order | `exact_value` / strong, `exposed` | the same |
| `raise ValueError` to `KeyError`; `pytest.raises(KeyError, match='.*')` | `exact_error_variant` / strong, `exposed` | the class, as a bare `raises` does |
| same change; test_a `raises(KeyError, match='empty')`, test_b `assert parse('1') == 1` | `weakly_exposed` | the raised class and message |
| same tests with the bodies swapped between the names | `exposed` | the same |
| `fmt` f-string `"ID:{n}"` to `"NO:{n}"`; test_a `assert len(fmt(7)) == 4`, test_b `fmt(7)` then `assert other == "x"` | `exposed` (inferred from `sink_alignment.rs`) | only the length, which did not change |
| `assert_that(parse('1')).is_equal_to(2)` | no assertion, `weakly_exposed` | the result, through an opaque helper |
| `'port': 8080` to `80`; `assert build()['timeout'] == 8080` | `exposed` | only the sibling key |
| `class Cart: def total`; `assert other.total() == Cart.LIMIT` | `exposed` | a method on an unrelated receiver |
| `from src.other import parse`; `assert parse('1') == 2` | `syntactic_call`, `weakly_exposed` | another module's function |
| changed `return content_type(x)` | `static_unknown` (`metaprogramming`) | n/a: `type(` substring |
| `import os`; changed `return pos.x + 1` | `static_unknown` (`missing_import_graph`) | n/a: `os.` inside `pos.` |
| changed `return 'lambda x'` | `static_unknown` (`unsupported_syntax`) | n/a: text in a string |
| `client.patch('/x')` in the related test | `static_unknown` (`mocked_module`) | n/a: an HTTP call, not `mock.patch` |

The same run confirmed the rows the rules below keep (examples marked
"unchanged"); the second and third probe batches were re-run for this spec
on the same scratch copy. Rows and examples marked "inferred" come from
reading the code, not from a probe.

Three lines of RIPR-SPEC-0028 disagree with the code. 0028 calls
`assertNotEqual` an exact-value oracle, `!=` a "smoke-style ... broad"
oracle, and `isinstance` a "broad-type" oracle. The code gives all three
`relational_check` / weak, and no broad-type kind exists.

RIPR-SPEC-0107 defines the error-path gate for Rust and excludes Python.
The Python gate (`classify.rs`, `error_path_oracle_ok`) reads a single
`strongest_kind`: the last related test among those of the highest
strength, after sorting by relation rank, strength, file and test name.
Within one test, `strongest_assertion` likewise keeps the last assertion of
the highest strength, and sink alignment reads only that assertion's text.

## Behavior

A change that adds a case to a rule below, or narrows one, goes in an addendum
file under `RIPR-SPEC-0238.d/` (see `docs/SPEC_FORMAT.md`, Addenda), not in this
file. Addenda are normative and are read together with this spec. A change
that replaces a rule, and every acceptance example, still edits this file.

### One authority

`python/oracles.rs` stays the single classifier of Python assertion kind
and strength. `python/related_tests.rs` stays the single relation
authority, `python/static_limits.rs` the static-limit authority,
`python/sink_alignment.rs` the alignment authority, and
`python/classify.rs` the verdict ladder. No renderer or caller re-derives
any of them. Python reads fixed strengths; the `[oracle]` policy settings
(`mock_expectation_strength`, `broad_error_strength`) do not apply to
Python today.

### Related-test order for one changed line

Candidates are ordered per owner by relation rank, strongest assertion, file
and test name. For one changed line, adjacent candidates of equal relation
rank and strength are reordered by whether the test passes, by keyword, a
parameter of the owner that the changed line (or the line it replaces) reads:
for `if age > max_age:`, a test calling `unsign(signed, max_age=10)` leads one
that never passes `max_age` (#15292). A keyword on a call spelled like the
owner leads a keyword on another call (a caller that forwards it), which leads
none. An attribute of the same spelling (`policy.max_age`) is not a read of
the parameter. The first row, the `Related test` headline, the repair
placement and, among equally credited assertions, the one reported as
observed follow that order. It is display and placement order only:
positional arguments are not matched, the callee is matched by spelling, a
weaker test never leads a stronger one, and the class does not depend on it.

### Assertion table

Only the test function's own body is read. The walker enters `if`, `for`,
`while`, `with`, `try`, `try*` and `match` bodies, handlers, `else` and
`finally`, and `with` item expressions. It does not enter a nested `def`,
`class` or `lambda`, and it does not follow a helper function. An
`await`ed call is not read.

`assert <expr>`, first match wins:

1. a comparison with any `==` in its chain: `exact_value` / strong
   (rule 1 narrows this to chains whose operators are all `==`);
2. a single `is` whose one side is the literal `True` or `False` and whose
   two sides are not the same tokens (`f(x) is False`, `True is f(x)`):
   `exact_value` / strong, like `== True|False`, whatever `f` returns (#15250);
   a whole assertion comparing a call result to `None` with a single `is`,
   in either operand order, likewise records `exact_value` / strong. Its
   exposure credit follows the concrete return-or-raise rule in RIPR-SPEC-0028
   (#18100 J2). Any other comparison (`!=`, `<`, `<=`, `>`, `>=`, `is`, `is not`,
   `in`, `not in`, including `is not None|True|False`):
   `relational_check` / weak;
3. a call to `isinstance`: `relational_check` / weak;
4. any other call: the call table below, else `smoke_only` / smoke;
5. anything else (a name, `not x`, `a and b`, a subscript): `smoke_only` /
   smoke.

A call statement or `with` item, by the last dotted segment of its callee:

| Last segment | Kind / strength |
| --- | --- |
| `assertEqual`, `assertDictEqual` | `exact_value` / strong |
| `assertListEqual` | `unknown`, shape `unknown_custom_helper`; the bounded standard unittest context in RIPR-SPEC-0028 promotes to `exact_value` / strong |
| `assertIn`, `assertRegex`, `assertNotEqual` | `relational_check` / weak |
| `assertTrue`, `assertFalse` | `smoke_only` / smoke |
| `assertRaisesRegex` | `exact_error_variant` / strong |
| `assertRaises` | `broad_error` / weak |
| `raises` as `pytest.raises` or bare `raises`, as a `with` item, with `match=` | `exact_error_variant` / strong |
| the same without `match=` | `broad_error` / weak |
| `assert_called`, `assert_called_once`, `assert_called_with`, `assert_called_once_with`, `assert_any_call`, `assert_has_calls`, `assert_not_called`, `assert_awaited`, `assert_awaited_once`, `assert_awaited_with`, `assert_awaited_once_with` | `mock_expectation` / medium |
| other segment starting `assert_`, or `assert_that` | `unknown`, shape `unknown_custom_helper` (rule 28 re-reads proven numpy.testing and assertpy equality) |
| anything else | no assertion recorded |

Strength ranks are strong 5, medium 4, weak 3, smoke 2, unknown 1. Only
strong credits `exposed`. A test with no recorded assertion reports
`unknown`, rank 1, and reads reach-only. The oracle shape (output, status
code, field, boundary, exact, exception, mock, helper) is evidence only and
never changes kind or strength.

This table is the existing behavior and is normative, with rules 1 to 3,
12, 14 and 15 below and the RIPR-SPEC-0028 `assertListEqual` context as
the changes (rule 15 changes row 5 for `and`).
Rule 13 changes relations and, for pytest's callable form, reads `match=`
as `broad_error`. Rule 17 reads a mock assertion
as strong for one credit branch only; its table row is unchanged.
Rule 6 likewise reads a proven class-only exception assertion as strong for
one changed raise only (#12952); the general class-only table row stays weak.

### Oracle admission rules

1. **Duplicative or mixed equality is not exact.** An `==` comparison,
   or an `assertEqual`, `assertDictEqual` or (rule 12)
   `self.assertAlmostEqual` call, whose two compared
   operands are the same token sequence, ignoring whitespace outside
   string literals, assigns `relational_check` / weak. It cannot
   discriminate a change to the code both sides run. This mirrors
   RIPR-SPEC-0231 step 3. In an all-`==` chain only a chain whose every
   link is such a pair is weak: `fee(10) == fee(10) == 30` still pins the
   result through its last link. A side made only of `ANY` reads the same
   way (#17967): `unittest.mock.ANY` equals everything, so `f(2) == ANY`,
   `assertEqual(f(2), mock.ANY)`, `f(2) == [ANY]` and
   `f(2) == {"size": ANY}` (a non-empty list, tuple or dict display whose
   every element or value is `ANY`) fix a shape and dict keys but no value.
   The reading follows the binding, not the spelling: a bare name counts
   only when a module-level `from unittest.mock import ANY [as X]` binds it,
   and `<r>.ANY` only when `<r>` is bound to `unittest.mock` by a
   module-level import (`from unittest import mock [as r]`,
   `import unittest.mock [as r]`). An import inside a module-level `try`
   or `if` suite binds the same module global and counts the same way,
   and an import inside a function counts for expected sides inside that
   function only, while that function binds the name once and no nested
   scope in it binds the same name. A module-level assignment aliasing one
   of the module's bindings, or a wildcard-only display of them
   (`anything = mock.ANY`), binds the same wildcard under the alias name,
   under the same bound-once and no-nested-binding conditions. They apply to
   every name on the way, so an alias of a rebound `mock`, `ANY` or alias
   keeps the exact reading. A list or dict display counts only while the
   file does nothing with its name but compare it: `anything[0] = 8`,
   `anything.update(k=8)` or passing it to a call may put a pinned value in
   it. A top-level `mock` (`from mock import
   ANY`, `import mock`) keeps the exact reading: it may be the backport or a
   project module of that name, such as `tests/mock.py` on pytest's rootdir
   path, and the file alone cannot tell them apart. The bound name must be bound once in the file, with
   no rebinding, no function or class body binding the same name and no
   assignment to an `ANY` attribute. An enum member or project constant named
   `ANY`, a conditional import whose other branch binds the name, an import
   local to a different function and a display that mixes `ANY` with pinned
   values keep the exact reading. A hand-written matcher
   object reads the same way as `ANY` only when the test file itself proves
   it permissive: a module-level class bound once, with no nested scope
   binding the same name, whose single `__eq__` body is exactly
   `return True` or `return isinstance(other, ...)`, used directly
   (`f(2) == Anything()`) or through a module name bound once to an instance
   of it (`IS_INT = IsInt()`). An imported matcher, a value-comparing or
   multi-statement `__eq__`, a class with no `__eq__`, and a rebound matcher
   class or instance name keep the exact reading. A comparison chain that mixes `==` with any
   other operator (`int('1') == 1 < parse('x')`) also assigns
   `relational_check` / weak: the operand the owner result sits in may be
   compared only by the other operator.
   An expectation computed from the code under test is the same emptiness
   behind a binding or a rewrite (#11531). Once workspace owners and tests are
   known, an exact comparison of two operands is also weak when the workspace
   owners at the root of one side's value (after reading the test's local assignments, the
   `setUp`/`setUpClass`/`setup_method` attributes and class attributes of its
   class and same-file bases, module constants and fixture bodies) are reached
   by the other side's calls, closed over the owners' own bodies (a forwarder
   `def g(x): return f(x)`): `self.expected = f(2)` then
   `assertEqual(f(2), self.expected)`, `EXP = f(2)`, `e = f(2)`,
   `assertEqual(f(2), g(2))`, `assertEqual(f(2), f(2) + 0)` and
   `assertEqual(f(2), f(1) * 2)`; so is a side that is an owner call minus,
   divided by, or xor-ed with the same call (`f(2) - f(2)`). The read is over
   the expression text, not a form allow-list, so an unrecognized expression
   that mentions the owner demotes; a literal, an independent name, or a call
   of a function unrelated to the other side keeps its credit. Only a call at
   the root of a side's value counts: a call inside the arguments of an owner
   call is an input of that call, neither a root nor expanded through bindings,
   so an input both sides read (`n = make_n()` then `f(n) == n * 2`,
   `parse(t) == reference_parse(t)`) keeps its credit. A dotted call resolves
   to an owner only through an imported name, `self`/`cls`, or a receiver the
   test built from an owner call; `d.get('k')`, `''.join(..)` and `f(x).get(..)`
   do not match a same-named owner. A builtin protocol entry (`hash`, `len`,
   `str`, `repr`, `bool`, `iter`, `next`, `reversed`; the builtin itself, not
   imported, rebound or a method) is a call of the dunder it runs when its
   argument constructs a workspace class that defines that dunder, inline or
   through a name bound from such a construction: `hash(v) ==
   hash(Ver("1.0"))` with `v = Ver("1.0")` relates `__hash__` to itself and
   is weak, while `hash(Ver("1.0")) == hash(("1", "0"))` and
   `len(cache) == len(expected)` over a plain list keep their credit
   (#17849). A method call on an instance resolves the same way when
   the receiver is a workspace class constructed inline (`K().size()`) or a
   name whose every binding is one whole construction of it (`k = K()` then
   `k.size()`), and that class is the only workspace definition of a
   callable of that name: `expected = k.size()` then
   `assert k.size() == expected` is weak. The class name must reach the
   test through one import of the owner's own module (`from ver import K`,
   `import ver` then `ver.K()`) and be bound or defined by nothing else in
   the test file nor be a test parameter; the method must directly follow the construction; and the
   receiver name must be no test parameter, share no line of the file with
   a walrus, `global`, `nonlocal`, `case`, `as`, `for`, `import` or `del`,
   and be used by the test for nothing but its construction and calls of
   that method. Such a proven call relates only to another proven call of
   the same method, never to a call resolved by name alone. So a reference
   of the same name (`statistics.mean(..)`, `REF.mean()`, a class the test
   file defines, a same-named class of another module), a method of an
   attribute (`K().log.count(1)`), a before-and-after comparison around a
   mutation the test writes through the receiver (`before = s.count();
   s.push(1)`), and a
   receiver the test did not build from the class keep their credit
   (#21738). A method that mutates its own receiver, or a mutation through an
   object handed to the constructor, is still read as relational, as the
   same function comparison is. Residual credit kept by these guards: inherited methods, a
   receiver from a fixture, a method name several classes define, and a
   forwarder to the method. Known limits, all keeping credit rather
   than demoting: bindings and forwarder bodies are followed to a fixed depth
   of four; a test file that does not parse contributes no bindings; owner
   matching is by name, so same-named methods of different classes reached
   through an imported or `self` receiver are not told apart. The pass is
   `derived_expectation.rs`, pinned by `derived_expectation_tests.rs` and the
   `py-derived-*` corpus cases.
2. **A trivial message pattern is a broad error.** A `pytest.raises`
   `match=` value, or an `assertRaisesRegex` expected-regex argument,
   that is a string literal (any `r`, `b` or `u` prefix) whose content is
   empty or is one of `.*`, `.+`, `^`, `$`, `^.*$` or `(?s).*` assigns
   `broad_error` / weak. It pins only the exception class, as the call
   without the pattern does. A literal pattern containing an unescaped
   `|` outside a character class (`[...]`) also assigns `broad_error` /
   weak, because an alternation can admit
   both the old and the new message (`'empty|blank'`). The
   expected-regex argument is read positionally or as the
   `expected_regex=` keyword. A pattern that is a bare name the test file
   assigns exactly once, to a plain string literal, is read as that
   literal (`pattern = '.*'` then `match=pattern` is `broad_error`); a
   name assigned more than once in the file is not resolved. Any other non-literal pattern keeps
   `exact_error_variant` / strong (Decision 5).
   Change-aware reading (#9185): when the changed line is a message-only edit
   of one `raise Exc("...")` (same exception expression, one message
   argument on each side), the old and the new message are both known. The
   message is a string literal, an f-string, or a literal `"..." % value` /
   `"...".format(...)` template whose interpolated values are names, dotted
   attributes, literals or tuples of them (#17760). Each value is unknown
   text, and the edit is read only when both sides interpolate the same values
   with the same conversion and format spec, in the same order. A pattern
   matches such a message when it matches inside one literal run, and matches
   neither when no match can cover a literal character (its outcome then
   depends on the values alone, which the edit does not change); a pattern
   that may straddle a value and the literal text fails open. When a `raise`
   has several arguments and the edit changes the text of one of them and
   nothing else of the statement, also over several lines, the other
   arguments are unknown text around that message in the same way (#22772:
   `raise ValueError("invalid statement", text)` shows
   `('invalid statement', 'x')`, and a project class builds a text of its
   own). A message that `repr` would escape is not read there, and neither
   is a test that names the caught exception again after the `with` header.
   If EVERY
   strong `exact_error_variant` assertion of the strong related tests is a
   `pytest.raises(E, match=...)` or `assertRaisesRegex(E, ...)` with a
   pattern, written as a literal or as `re.escape("...")`, that matches both
   messages (`re.search` reading: characters, `.`, `\d` `\w` `\s` and their
   opposites, sets, escaped punctuation, counts, anchors and uncounted
   groups, #17973, #20809), the patterns pin only the exception
   class and the finding is `weakly_exposed` with missing discriminator
   `message "<new message>"`. A literal pattern that matches NEITHER message
   cannot pass against the changed raise before or after the edit. The
   related test is taken to pass before the edit, so the exception it
   catches comes from a different raise (a sibling `raise` whose
   `assertRaisesRegex` shares the owner, #16972, or a raise in a callee such
   as wcwidth `clip`'s painter, #17580), and the pattern counts with the
   non-discriminating patterns; this reading applies only when the raised
   class is `BaseException` itself or another builtin exception other than
   `KeyError` that neither the owner module nor the owner's own scope binds,
   or a class the owner module binds exactly once, at top level, with no
   decorator or keyword, one base and a body of only `pass`, `...` or a
   docstring, whose base is such a builtin or another such class
   (`class ParseError(ValueError): pass`, #17973), in a module that assigns
   no dunder attribute, so `str()` of the exception is its one message argument, and only when no
   `try` or `with` block of the owner encloses the changed raise, which could
   re-raise its message wrapped in text the pattern matches, and the raise is
   not inside a nested `def` or `class` of the owner, which such a block could
   call (the owner must be a module-level or class-level `def`; any other
   owner fails open; a `try` or `with` elsewhere in the owner cannot catch the
   raise, #17580), and only
   when no related test may rebind the class, since a rebound class can give
   `str()` other text. Only syntactic writes count: the test's file assigns
   that attribute anywhere (top level, `setUp` or the test,
   `subject.ValueError = Tagged`), including in a file with a dynamic namespace
   writer; the test carries a `patch` decorator; or
   its body or a requested fixture assigns the attribute or calls a writer
   whose own arguments name the class (`setattr(subject, "ValueError", ...)`,
   `monkeypatch.setattr("mod.ValueError", ...)`, `patch("mod.ValueError")`,
   `patch.object(subject, "ValueError", ...)`, `patch.multiple(subject,
   ValueError=...)`, `vars(subject)["ValueError"] = ...`). Adjacent ordinary
   string literals in these writes form one class name (`"Value" "Error"`,
   #17068). A regex literal
   `"ValueError"`, a read such as `alias = builtins.ValueError`, a callee such
   as `dispatch` and a writer's name used as a message string (`msg="patch"`)
   are not writes. A writer call outside the test body and its requested
   fixtures (at module level, in `setUp`, in an unrequested autouse or
   `conftest.py` fixture), a class decorator and a computed name are not read. A wrapper
   outside the owner (a calling function or a decorator that re-raises the
   message with a prefix) is not read, so a pattern on that wrapped text can
   still read as matching neither; that residual can read `weakly_exposed`
   for a test that does discriminate (a missed credit), never `exposed` for
   one that does not. Under the same conditions on the raised class and
   the owner, a strong assertion whose expected classes are all listed
   builtin exceptions (`pytest.raises(IndexError, ...)`,
   `assertRaises((IndexError, TypeError))`) that the raised builtin is not an
   instance of (neither the raised class nor one of its builtin ancestors)
   never catches the changed raise, with the old message or the new one, so
   it observes a different raise whatever its pattern or joined
   `str(exc.value)` comparison and counts with the non-discriminating
   assertions (#17580, the python-semver `Version.parse` instance). Each
   expected name must resolve to the builtin in the test: neither the test
   nor its module binds or imports it, the module has no star import, and the
   test, its decorators and requested fixtures write no attribute of that
   name. `Exception`, `BaseException`, a custom class and an `OSError`-family
   class are not read. A missed binding there can only skip an assertion that
   does catch the raise, a missed credit, never an `exposed` reading for one
   that does not. The wrapper residual above applies here too: a caller or
   decorator outside the owner that re-raises the message as another class
   (`raise RuntimeError(f"... {error}")`) is not read. Test-side translation
   is read, and both readings (matches neither, another class) then fail
   open for that assertion (#17580 review): a `try` or `raise` statement
   anywhere in the related test's body (`except ValueError as e: raise
   IndexError(str(e))` inside the assertion), a `with` statement whose items
   are not all exception assertions (a nested or multi-item `with` whose
   `__exit__` could translate), a call in the assertion's body or callable to
   a function the test module defines or to a `self.` method other than a
   unittest `assert*` / `fail*` method, or a same-module forwarder between
   the test and the owner. In the two-step
   `name = "..."` form, the enclosing-block conditions are read at the
   resolved `raise Exc(name)` line, not the changed assignment. One pattern that matches exactly one of the two
   messages, other regex syntax (alternatives, counted groups, look-around,
   back-references, `\b`, flags), any regex syntax where the changed `raise`
   has several arguments and the test names the caught exception again after
   the `with` header, a computed pattern, a comparison of
   `str(exc.value)`, an unreadable interpolated message (a call, subscript or
   operator value, a changed value, or an unreadable `%` / `format`
   specifier), an exception class change and a
   matches-neither pattern under any other raised class fail open and keep
   the existing verdict.
   An added or multi-line `raise` (#21288) gives no old and new message on one
   line. The whole statement is then read from the owner's source: when no
   literal `match=` pattern of the strong related tests can match its message,
   and each can match another `raise` of the owner's own body, or misses the
   old message as well, the edit is `weakly_exposed`. A pattern that the old
   message may satisfy fails on the new one when the test reaches the
   statement, so an edit loses credit to it only when every owner call of the
   test is read to miss the statement. A reach that cannot be read keeps the
   existing verdict. An added `raise` has no old message, and a test that
   passed before it ended in another `raise`; there an unread reach is
   `weakly_exposed` too, unless the assertion's own calls are read to reach the
   statement or to miss every other `raise` the pattern can match.
   The conditions on the class, the enclosing blocks and the test's own code
   are those above. A pattern that may match across an interpolated value, a
   pattern no readable raise of the owner answers, an assertion without
   `match=` and a message that is only a value keep the existing verdict.
   Same-message sibling reach (#17016): a literal pattern that matches the old
   message and rejects the new one can pass on an unchanged sibling `raise` of
   the same exception that still carries the old message, without executing
   the edited raise. When the owner's own body holds such a sibling, that
   pattern keeps the existing verdict only when static evidence establishes
   that every strong owner call represented by the candidate reaches the
   edited raise before any same-message sibling. The reach proof is strict:
   an opaque input, an unreadable owner call, a potentially intercepted owner,
   or control flow outside the plain literal `if` proof cannot establish it.
   In those shapes the pattern counts with the non-discriminating patterns and
   the finding is `weakly_exposed` with missing discriminator
   `message "<new message>"`; a missed credit is allowed, a false `exposed`
   is not.
   Argument evaluated first (#18850): when the changed line is a predicate
   and EVERY strong `exact_error_variant` assertion of the strong related
   tests carries such a literal pattern that matches none of the owner's
   raise messages, while its body passes another call's result as an
   argument of a call (`Config(retries=int("x"))`), the argument is
   evaluated before the owner and can raise the expected error itself. The
   assertion is then not established to observe the owner and the finding is
   `weakly_exposed`. This reading applies only when every `raise` of the
   owner is `raise Exc("literal")` of a builtin class under the `str()`
   conditions above, with no cause, and the owner holds no `try` or `with`
   block; an f-string or computed message, a pattern with regex syntax, the
   callable form, a comparison joined after the body and a body with only
   literal arguments keep the existing verdict. A changed `raise` line
   (#19721) reads the same way, except that the old line must itself be a
   single-line `raise Exc("literal")` and its message counts as one of the
   owner's: a pattern that matches the old message fails after the edit, so
   it keeps its credit. Any other old line keeps the existing verdict.
   Where the matches-neither reading above also applies, the finding gives
   this one: a better pattern alone cannot make the test reach the raise.
   The class-build credit (`strong_oracle_observes_constructor_call`,
   RIPR-SPEC-0028) also requires the exception body to be that one
   construction, bare or bound to a plain name, whose arguments cannot
   raise themselves: literals, signed numeric literals, local names and
   displays of those (`Config(retries=[0][::0])` raises before the build). Any other statement or
   expression around it (`check_retries(-1); Config(retries=-1)`,
   `[int("x"), Config(retries=-1)]`) can raise the expected error before
   the class is built, or after a constructor that no longer raises, so the
   assertion passes with either version and the credit is withheld
   (#19746). The body ends where the `with` block ends: a rule 14
   comparison of the raised error after the block
   (`assert str(err.value) == "..."`) is not a statement of the body, so it
   does not withhold this credit or count as a call in the body (#19746
   item 5).
   The `with` header must list the exception assertion alone: another item
   (`with pytest.raises(E), contextlib.nullcontext(check_retries(-1)):`)
   runs before the body and can raise the expected error itself, so it
   withholds the credit, whatever its order or `as` binding. A cached fact
   that predates the recorded item count withholds too (#20167).
   The two-step form reads the same way: when the changed line is a plain
   `name = "..."` assignment (one name, one string literal on each side, the
   same name) and the owner function mentions `name` as a whole identifier
   exactly twice, the assignment and one later single-line
   `raise Exc(name)` with no cause and no keyword, the message is resolved
   through that raise and the rule above applies to the old and the new
   literal. Any other mention of the name (a rebind, a second use, a
   transforming call, a parameter, a nested scope, a raise before the
   assignment), a dynamic scope read (`locals`, `vars`, `globals`, `exec`,
   `eval`, `setattr`) or a non-function owner leaves the message unresolved
   and keeps the existing verdict (#9185, the attrs `default_if_none`
   instance).
   A multi-line `raise Exc(` reads the same way when the changed line is its
   one message argument between the opening `raise Exc(` line and a closing
   `)` line, or that argument followed by the closing `)` on the same line
   (the wcwidth form `    f"...")`, #17760).
   Class-attribute text (#15294): when the changed line is a message-only
   edit of a one-line `name = "..."` or `name: T = "..."` directly in a class
   body (the owner is the class), the change is `exposed` only if a related
   oracle test carries a literal that the old text accepts and the new text
   rejects, with each `{...}` placeholder read as a wildcard. The literals
   read are: the `match=` / `assertRaisesRegex` pattern (literal characters
   and the `.` wildcard only, searched as a substring), the string operand of
   an `assert x == "..."` or `assertEqual` (it must equal the whole
   text), and the string operand of `assert "..." in x` or `assertIn` against
   a non-literal container (a substring). The whole statement is read, so
   it may span lines, and each conjunct of a positive `and` chain is read on
   its own (`assert len(e.value.args) == 1 and str(e.value) == "..."`,
   #15646), including a conjunct weaker than the one that grades the
   assertion; an `or` operand or anything under `not` pins nothing. At least half of the literal must
   match fixed characters of the old text; against the new text one fixed
   character is enough, and a non-empty new text made only of placeholders
   rejects nothing (an empty new text rejects every non-empty literal). A literal shorter than four characters pins only through
   whole-text equality. Call arguments,
   assert messages, `!=`, `not in` and two-constant comparisons pin
   nothing. A compared literal pins only when its other operand is tied to
   the changed text (#15646): it reads an attribute of the changed name, names
   the owner class, or reads a test-body name bound to the error a
   `pytest.raises` / `assertRaises` block or an `except` clause catches, or
   bound from an expression that does one of these. A name with any other
   binding in the test body is not tied, so `label = "old text"` followed by
   `assert label == "old text"` pins nothing, and neither does a fixture
   parameter or another function's result. A name may read itself
   (`message = message.strip()`) once another binding ties it. A tuple or
   list target takes a tuple or list value element by element; any other
   unpacking, a loop target, an import alias, a `:=` target and a nested
   definition's name and parameters bind opaquely and tie nothing. An
   augmented assignment is not read as a binding. The tie is by spelling:
   any operand that mentions the owner class or an attribute of the changed
   name counts, whatever value it finally yields. The `match=` /
   `assertRaisesRegex` pattern is tied to the caught error by its form.
   Otherwise the change is `weakly_exposed`
   with missing discriminator `class attribute <name> text "<new text>"`;
   when a literal told the texts apart on an operand that is not tied, the
   reason names that operand.
   A decorated or multi-line constant keeps the existing verdict.
   Class-attribute value (#16009): when the changed line is a one-line
   `name = value` or `name: T = value` directly in a class body with a
   non-string value, the change is `exposed` only if a related oracle test
   reads `name` or calls a method of the class that reads it, directly or
   through a same-class call (an attribute read `.method` of the test
   body on an instance of the class: the class under a name the test
   imports from the owner's module, an inline construction of it, a local
   bound once by plain assignment to such a construction, or a setup or
   fixture receiver the relation reader binds to the class; `.method` on
   another object, such as a different class's same-named method, does not
   count, #18854). Any test that mentions `name`, related to the class or not, also
   keeps the existing verdict. Otherwise the change is `weakly_exposed` with
   missing discriminator `class attribute <name> value <new value>`, and the
   reason lists the reading methods. The rule keeps the existing verdict
   when the readers cannot be listed from the class alone: the class has a
   decorator or a keyword, or a base whose readers the file does not show;
   the name is a
   dunder; the old or new value is not a plain value (a non-string
   constant, a name or dotted name, or unary, binary, tuple, list or set
   forms of those); another class-body statement (an alias such as
   `annual = years`), a nested class or a dunder method reads the name or a
   reader; no method reads the name; or code of the same file outside the
   class mentions the name or a reader. A base shows its readers when it
   is `object`, or a name bound exactly once in the module by a top-level
   `class` statement with no decorator or keyword, whose own bases show
   theirs and whose body has no reflective read (`__init_subclass__`,
   `__getattr__`, `__getattribute__`, `__set_name__`, `__dict__`,
   `__class__`, `getattr`, `vars`, `dir`, `type`, `inspect`); its methods
   are then same-file code outside the class, scanned for the name and the
   readers like the rest of the file (#17970). An imported, dotted,
   computed, rebound or twice-defined base keeps the existing verdict, and
   so does any base but `object` on a class nested in another class, whose
   enclosing body can rebind the base name. A test that reaches a reader only through a helper in another source file
   is not seen.
   Class dunder binding (#16009): when the changed line binds a dunder
   directly in the owner's class body to a plain value, whether it rebinds
   it (`__bool__ = nonempty` -> `__bool__ = empty`), adds it
   (`__nonzero__ = __bool__` with no old line) or renames it
   (`__bool__ = x` -> `__nonzero__ = y`), Python invokes the binding through
   syntax on an instance, which the preview adapter cannot bind to the
   class. If related oracle tests exist and none names the dunder in code
   or uses a protocol the adapter reads for it (the dunder protocol readings
   used for reach, plus `bool(` for `__bool__` and `__nonzero__`), the change
   is `static_unknown` with static limit `dynamic_dispatch`, not `exposed`.
   Otherwise the existing verdict stands. Mentions in comments, strings and
   docstrings do not count. `__eq__`, `__ne__`, `__hash__`, `__str__`,
   `__contains__`, `__enter__` and `__exit__` need the dunder spelled,
   because `==`, `!=`, `hash(`, `str(`, `in` and `with` on any value do not
   show dispatch through the class. Known limit: the remaining protocol
   readings (`len(`, `iter(`, `next(`, subscripts) still credit any use. Implicit truthiness
   (`if obj:`, `assert obj`, `not obj`) is not read as dispatch through
   `__bool__`, so a test that only uses it also gets the limit. A decorated
   class (a decorator can synthesize or wrap dunders) and a multi-target
   binding (`__a__ = __b__ = x`) are not read, and keep their verdict.
   Recorded container (#16010): when the changed line rewrites a
   `self.name.<mutator>(..)` statement (`append`, `appendleft`, `extend`,
   `extendleft`, `insert`, `add`, `update`) of an ordinary method, or a
   `NAME.<mutator>(..)` statement on a module-level name in a top-level
   function, the edit changes what the container holds, not what the owner
   returns. It is `weakly_exposed` with missing discriminator `the values
   <owner> records in self.<name>` (or `in <NAME>`) when no oracle-eligible
   related test names the container or a function that reads it. The
   advice asks for an assertion on the recorded values, not only the size.
   A test that calls a reader keeps the existing verdict when the read can
   distinguish the edit. For a private container, a reader whose only
   container read is direct `len(self._name)`, or a same-file caller of
   such a reader, does not distinguish a value edit that calls the same
   `append`, `appendleft` or `insert` on both sides: those sequence
   mutators add one value either way, so the gap names the size-only
   observation (#16569). A set's `add` is not assumed to preserve size:
   `add(n)` to `add(n - n)` can collapse two distinct recorded values into
   one, which a size assertion discriminates. A derived argument such as
   `len(str(self._name))` may observe the values and keeps the existing
   verdict, as does any reader of the values. Size-only inference requires
   the builtin `len`: a module or local binding, a parameter named `len`,
   or opaque module bindings such as a wildcard import keep the existing
   verdict when a test calls the reader. Unread-container gaps are unchanged.
   For a private container, a reader or container mentioned only in the
   failure message of a direct bare assertion in an undecorated synchronous
   test does not observe the edit. Python evaluates the message only on failure.
   A standalone string literal after the docstring position in the same test
   also discards its value. Spelling a reader or container there supplies no
   observation. Formatted strings can execute expressions and retain the usual
   reader scan.
   Two bounded private-list observations yield `static_unknown` when no
   eligible test pins another recorded value. A standalone, argument-free
   method call discards its result when the reader only returns a slice
   (`self._name[-1:]` or `self._name[:]`). Static analysis cannot tie a
   possible exception or side effect of that call to the changed value.
   A direct `assert obj._name[0] == <integer>` after an `append` rewrite
   also leaves discrimination unknown when the initializer assigns a list
   containing one integer. The analysis cannot establish that an appended
   value reaches the already occupied first position.
   For a private list initialized from a list literal, a test that calls its
   slice reader only on a separately constructed instance does not establish
   an observation of the instance modified by the owner. The bounded
   straight-line check returns `static_unknown` when no content read of an
   instance follows that instance's own owner call: a read of another
   instance, or a read placed before the call, does not observe the recorded
   value. A direct assertion of
   a slice's truthiness, identity against None, integer comparison on its
   builtin length, or equality with the same slice reader on the same local
   also leaves its changed contents unestablished. A compound or separate
   content comparison can still establish a value read. For a fixed-width
   list appended on both sides of an edit, a simple reader may select
   one element of the latest row. Reading an element with the same expression
   on both sides, or an index that cannot be resolved to a changed element,
   also yields `static_unknown`. Negative indices and a local bound to a
   literal index are resolved against the row width. An additional observed
   reader of the changed value retains the existing verdict.
   The same exclusions apply when checking public or module container names
   in an oracle-eligible related test. Unrelated tests, foreign imports and
   fixture or hook checks retain their original visibility limits.
   Existing guards for fixtures, setup receivers and attached value helpers
   still apply.
   Readers are the functions and methods of the
   same file whose body names the container as a whole word, closed over
   same-file functions that name a reader. The existing verdict is kept
   when the readers cannot be listed: the name is a dunder; the line is
   added without an old side; the recorded argument on either side calls,
   assigns (`:=`), awaits, yields, divides (`/`, `//`, `%`) or subscripts
   (`table[key]`), any of which can raise where a result pin sees it, or,
   when either side is the iterating `extend`, `extendleft` or `update`,
   names something another line of the owner uses; the owner is decorated or a dunder; for `self.name`, the class has
   bases other than `object`, keywords or decorators, or the container is
   not seeded in `__init__` by a fresh empty collection (`[]`, `{}`,
   `set()`, `list()`, `dict()`, `deque()`) or is named outside a function
   body; for `NAME`, the owner is nested in another function or the name
   is named outside a function body other than by one unindented fresh
   seed (`LOG = []`); the owner names the container on another line, names
   `self` other than as an attribute receiver, or is itself reached from a
   reader; a dunder method is a reader; the file uses `getattr`, `setattr`,
   `vars`, `globals` or `__dict__`; or a related test uses a fixture, a
   setup receiver or a value helper, uses one of those dynamic spellings,
   imports a reader under another name, lets a name it binds escape other
   than through an attribute access (`dump(c)`, `[c]`, `other = c`; a
   reader in another file), or calls a method of its own test class other
   than an assertion. A single-underscore `self._name` is taken to be read
   only in its file. A public `self.name` and every module-level name, even
   a single-underscore one, can be read by any importer, so they also keep
   the existing verdict when: a method of the class names `self` other than
   as an attribute receiver; the owner's file is a package `__init__`;
   module-level code of the file, or a default value in any `def` header,
   names the owner, the owner's class or a reader (a decorator
   registration, an import-time call or a module-level instance); the
   owner, or a same-file function it calls, names an import of the file or
   contains an import statement, since a function of another module may
   import the container inside its body, or calls, indexes or reads an
   attribute of one of its parameters other than `self` or `cls` (a
   callable the caller passes in, as in `return sink()`); another production file imports
   the module, a name from it, `*`, or a parent package with a plain
   `import src`; a conftest that declares a fixture or hook sits above any
   test; a related test uses a name it imports from any module other than
   the owner's, `pytest` or `unittest` (a helper module may read the
   container, as may code that reaches it through `sys.modules`); or any
   test, related or not, names the container or a reader, or imports the
   module itself, the container, a reader, `*`, a module with a `tests` or
   `test` segment, or a module under a directory that holds a test. A reader in a file RIPR did not read is not
   seen, nor an unrelated test reaching the container through a production
   function that looks the module up by string.
   A changed argument that the class of the error only stores
   (`self.status = status` in its `__init__`, which gives its base other
   arguments) leaves the class, `str()`, `repr()` and `args` as they were
   (#21907). When every strong error assertion on a direct call of the owner
   reads nothing else of the caught error, the finding is `weakly_exposed`
   and names the attribute as the missing check. The class and
   its bases must be readable in the owner's file and use the parameter and the
   attribute nowhere else; a caught error that is kept in a local, passed on or
   read by any other name keeps the credit, and so does a test of a function
   that calls the owner.
3. **A fluent helper chain is a custom helper.** A call statement whose
   callee chain contains a call whose last segment starts with `assert_`
   or equals `assert_that` (`assert_that(x).is_equal_to(y)`) assigns
   `unknown`, shape `unknown_custom_helper`, when the table gives no
   other kind for the outermost call. Today only the outermost segment is
   read, so the chain records no assertion and the owner reads as a gap.
   Rule 28 re-reads the numpy.testing and assertpy forms of this shape as
   equality when the test file proves whose they are.

### Per-test oracle selection

4. **Every strong assertion is read.** A related test's reported strength
   is the highest strength among its assertions (unchanged). Sink
   alignment reads every strong assertion of every strong oracle-eligible
   related test, not one text per test, among the assertions the
   RIPR-SPEC-0224 family filter admits for the changed line: a
   `pytest.raises` call never credits a changed `return`, whatever its
   body calls. The credit branches keep their
   order (see Sink alignment). A branch credits only when one assertion
   satisfies all of it: the branch's own token or call test, the owner
   identity check (module or class identity, read from the imports of the
   test that holds that assertion), the dict and list changed-element gate (rule 10), the
   f-string length gate (rule 11) and, for an attribute write, the
   co-observation check. No gate may be satisfied by a different
   assertion or test. The finding's oracle kind and `observed_sink` come
   from the first crediting assertion, branches in order, then
   related-test order, then source order; each related-test row and its
   `test_oracle` evidence keep the RIPR-SPEC-0224 selected assertion.
   When none credits, they come from the strongest related oracle (the last of equal
   strength in related-test order, as before this rule). The class never depends on assertion order or test
   names. This adds credit where an owner assertion was hidden by a later
   one, and removes it where today's gates were met by two different
   assertions. An assertion's text for every gate excludes its failure
   message. For `assert` it is the expression before any `, message`.
   For `assertEqual`, `assertDictEqual`, `assertAlmostEqual` and the
   other comparison calls it is the compared operands, positional or
   named (`first=`, `second=`), not a `msg` argument or keyword. An
   exception assertion compares no operand, so its text is the whole
   call (and, for a `with` item, its body) less any `msg`: the callable
   of rule 13 and its arguments count, and a rule 14 promotion uses the
   joined text that rule defines. An owner call that appears only in a
   failure message observes nothing.

### Error-path gate

5. **Python error-path family.** A changed line is in the error-path
   family when it is `raise` or starts with `raise `, `try:`,
   `except ` (with a space), `except* ` or `finally:`, or is a `with`
   line containing `raises(` (`probe_shape.rs`). This is the existing
   classifier and is normative, with one addition: a bare `except:` line
   is also in the family. Today it is not, so broadening
   `except ValueError:` to `except:` can be credited by a normal-path
   value assertion that never runs the handler.
6. **The error-path gate reads one assertion.** For an error-path change,
   `exposed` needs one assertion of kind `exact_error_variant` in an
   oracle-eligible related test that itself satisfies a credit branch
   under rule 4. A strong value assertion never satisfies the gate, and
   `broad_error` is weak, so it never credits. When no such assertion
   exists and the finding has a strong oracle, it reads `weakly_exposed`
   with the strong-but-orthogonal stage states. The gate no longer reads
   the single `strongest_kind`.

   Finding-specific class identity (#12952): a sole-line replacement from
   `raise OldError(...)` to `raise NewError(...)`, with identical indentation
   and literal constructor arguments and no cause or keywords, can read
   `with pytest.raises(NewError): owner(<literal arguments>)` (or
   `raises(OldError)`, see below) as `exact_error_variant` / strong for that
   finding. `OldError` and `NewError`
   must be distinct, single-bound top-level classes in the owner's module,
   each directly extending the unshadowed builtin `Exception` with only
   `pass` or literal-string body statements. Bases, decorators, metaclasses,
   class hooks and visible rebinding cannot stand in for this identity proof.
   The plain synchronous free-function owner is also single-bound and
   undecorated, and neither class name is shadowed in its scope.
   The shared scope scan conservatively refuses a lambda anywhere in this
   module and includes whole-module walrus targets among possible local
   bindings; this reading does not promise to resolve those wider scopes.

   The plain argument-free pytest test imports `pytest` canonically and the
   owner and the local class its context names directly, without aliases,
   from the exact owner module.
   Both symbols must use the same module spelling: `src.fx.core` and
   `fx.core` can load separate class objects from the same source file.
   Its selected context has one item, no `raises` keywords, and exactly one
   body statement: that owner call with positional literal arguments. It must
   be the first context reached after docstrings, `pass` or assertions the
   shared literal evaluator proves true. An earlier unproved assertion,
   context, early exit or conditional test path supplies no activation.
   Decorators, fixtures, parametrization, deferred bodies, dynamic namespace
   access, visible class/framework/builtin writes and unresolved identity
   refuse this reading.
   Builtin classes (#13869): either class may instead be a builtin whose
   hierarchy is fixed and whose constructor accepts any positional constants
   and returns exactly that class: `ArithmeticError`, `AssertionError`,
   `AttributeError`, `BufferError`, `EOFError`, `ImportError`,
   `LookupError`, `NameError`, `RuntimeError`, `TypeError`, `ValueError`
   and their listed subclasses `FloatingPointError`, `OverflowError`,
   `ZeroDivisionError`, `ModuleNotFoundError`, `IndexError`, `KeyError`,
   `UnboundLocalError`, `NotImplementedError` and `RecursionError`. The
   name must be unbound in the owner module before and after the edit, not
   written by another workspace file, and neither bound nor star-imported by
   the test. The two classes must be disjoint: neither is the other's
   listed ancestor (`KeyError` to `LookupError` stays weak), and a local
   sibling class is disjoint from every listed builtin. `OSError` and its
   subclasses (an `errno` argument selects a subclass), the `Unicode*Error`
   classes (fixed constructor arity), `StopIteration` and `SyntaxError` are
   not listed and keep the general reading.
   The context may name either class. Naming the new class passes after the
   edit and fails before; naming the class raised before the edit (a test
   written before the diff) passes before and fails after. Both distinguish
   the edit, and the evidence names which class the context rejects.
   Imported class on its sole construction site (#15356): the new class may
   instead be bound in the owner module by one plain, unaliased
   `from M import NewError` when the changed line is the only place the
   production tree names it. Exactly one workspace source is module `M`, the
   import resolves to it unshadowed, and it defines the name once as
   `class NewError(Base): pass` over `Exception` or a listed builtin, naming
   it nowhere else. The owner module names it only in that import and on the
   changed line, and no other production source or `conftest.py` names it.
   The old class is a listed builtin. The test imports the class by the same
   plain import, names it once, in `with pytest.raises(NewError):`, and that
   context runs the owner with constant arguments only (a callback or an
   object with a hook could raise the class itself). A class module spelled
   with a layout root the owner import omits (`src.verlib.errors` beside
   `verlib.core`) is a second module object and is not read. A passing context then saw an instance only the
   changed line can construct, and the old raise never produces one, so the
   base class may be an ancestor of the old class (`ValueError` to an
   imported `ValueError` subclass). A context naming the old or a base class
   passes against both raises and stays weak, as does the same spelling
   imported from another module, a second production use of the class, a
   class body other than `pass`, or any name the scan cannot count.
   An exact context with a literal `match=` pattern on an imported new
   class does not need the sole construction site, but it credits the swap
   only when the class's one defining module holds the same per-file
   admission and binds the name once by an undecorated, keyword-free class
   statement whose bases are builtin exceptions the module leaves unbound
   (`BaseException` and every builtin subclass), or same-module classes of
   that shape, and neither that module nor another workspace file may
   rebind the old raise's builtin name (`builtins.ValueError =
   InvalidVersion` makes the old raise construct the new class). A builtin
   instance is then never an instance of the new class. An alias of a builtin
   (`InvalidVersion = ValueError`, `from builtins import ValueError as
   InvalidVersion`), a decorator, a metaclass keyword, a base imported from
   another module or an unread module keeps the finding `weakly_exposed`,
   and the gap says static evidence cannot show the class is one of its own
   (#15356 residual).
   Module identity needs a separate positive per-file admission, defaulting
   to false and computed from the raw foreign-module view before legacy path
   refusal flags. Every supported dotted spelling is checked at all known
   import roots, including excluded source files, package prefixes, compiled
   code and parent symlinks. Unreadable paths, non-module path components,
   standard-library names and unread or active package initializers refuse
   the admission. Regular package initializers may contain only comments,
   docstrings and `pass`; namespace package parents are outside this reading,
   apart from the top-level `src` layout directory.
   Existing workspace import-environment checks remain required. A bounded
   exception admits the root `pyproject.toml`'s exact
   `[tool.pytest.ini_options] pythonpath = ["src"]` only for an owner inside
   that scanned, regular source root, with no other pytest/tox configuration,
   path alias, path setting, extra entry or `addopts`. The configuration read
   is capped at 64 KiB and initializer scans at 4096 directory entries.
   Unchecked bytecode still refuses admission. The legacy configured-path
   flag remains on shared owners for all other module-value passes.
   Framework identity needs a positive per-run admission fact, defaulting to
   false. An incomplete workspace scan, unresolved compiled-file index, or
   any visible `pytest` source module, package initializer or compiled shadow
   at the known import roots refuses this reading. Those roots include the
   workspace root and the directories containing the owner and tests. Source
   file metadata is checked directly, including files excluded from source
   discovery and symlinks; unreadable metadata cannot establish absence.
   Removing a shadow permits credit again on the next check even when cached
   source facts remain warm. This fact gates only this exception-class
   reading, not independent module-value evidence.

   The function path to the edited statement is read through bounded `if`
   arms over literal arguments, literal values, `not`, comparisons and the
   unshadowed builtin `len` of a known string. String lengths count Unicode
   code points. The walk permits only these branches, inert statements,
   raises and returns; it stops at the first raise or return. Reaching an
   unchanged expected-class raise, taking another arm, encountering unknown
   code, exceeding 16 nested arms or 128 visited statements, or lacking old
   text proves no credit. The literal guard reader is separately depth-bound
   to 16. In particular, `parse('abcdefghijklmnop')` reaches a
   `len(s) > 10` raise, but an empty string, short string, eight `é` code
   points or a prior return does not.

   This reading retains the original assertion and its own context as the
   observed sink. The related-test row reports `exact_error_variant` /
   strong, alignment is `direct` with reason
   `strong_oracle_observes_changed_exception_variant`, and
   `exception_variant_read` evidence names the class the context rejects
   and the class it accepts. Another strong assertion cannot donate its call
   or hide this context. A broad base class, a class other than the two
   swapped ones, tuple, alias, reexport, subclass relation, unresolved
   class, unchanged class or message-only edit receives no such credit.
   Callable-form assertions, `unittest`, builtin swaps outside the listed
   disjoint builtins and arbitrary class hierarchies remain outside this
   bounded reading. Static limits and the shared repair validator remain
   authoritative; no support-tier or schema change follows from this credit.

### Reach order

A test file is a file whose name starts with `test_`, ends with
`_test.py`, or is exactly `tests.py` or `test.py` (the Django `startapp`
convention), or any path component is `tests` or `test`. A test file
contributes only tests and any other file only owners, so `conftest.py`
and helper modules under `tests/` are never owners. Fixture bodies are
never resolved. The changed line belongs to the narrowest enclosing owner.

Relations, first match wins (rank, oracle-eligible):

- R0: a dunder method owner takes the RIPR-SPEC-0028 dunder path;
- R1: `syntactic_call` (5, eligible): `name(` at an identifier boundary
  outside comments and strings and not a `def` or `class` header,
  `Qualified.name(`, or, for a method or class-method owner, `.name(` on
  any receiver;
- R2: `import_alias_call` (4, eligible): `from M import name as alias`
  then `alias(`, a module import that reaches the owner module then
  `alias.name(`, or a submodule receiver by full dotted path;
- R3: `api_client_route_call` (4, eligible): `client.<verb>(` whose first
  argument is a string literal equal to one of the owner's static route
  paths, ignoring any query string. A route on a Flask blueprint bound
  once at module level as `NAME = Blueprint(..., url_prefix="...")` (or
  `flask.Blueprint`, with `Blueprint` or `flask` imported by an absolute
  flask import and bound nowhere else in the module) with a plain string
  prefix is read at the prefixed path, joined as Flask joins it (#17647);
  any other blueprint keeps the decorator's path. A
  whole-segment path parameter
  (braces or angle brackets, with or without a converter) matches one
  concrete segment the router accepts for its converter: untyped and
  `str` take any non-empty segment, `int`, `float` and `uuid` validate
  the value, and `path` or any unknown converter stays unmatched. The
  literal must be the whole first argument (`"/items" + x`, `"/items" % x`,
  `"/items".format(..)` and adjacent literals name another path), in the test
  call and in the route decorator alike (a decorator whose path is not a
  whole literal is a dynamic route registration, a static limit). The
  receiver is `client`, or a name bound once by assignment or `with ... as`
  from `client`, another receiver or a `TestClient(...)` construction (any
  alias chain length; an assignment, annotation, augmented assignment, tuple
  or `for`/`with`/walrus target, `def` or `import` of the same name anywhere in
  the body withdraws it; a call wrapped over lines or written `app = x` reads
  like its one-line form), or an
  `AsyncClient(...)` built over an application (`app=` or an
  `ASGITransport`). A client built over an application name imported from a
  module that is not where the owner's application comes from is a rival and
  does not relate: the owner's file imports the receiver from a module (the
  test must import it from that module), or defines it itself (the test must
  import it from that module or a package above it) and so is one built over
  another symbol of the owner's module. A client's application comes from the
  test body or, for a fixture parameter, from the nearest `@pytest.fixture` of
  that name (the test's module, then `conftest.py` up the directory chain)
  whose every `return` or `yield` builds a client over one imported name. Only
  a client built over the owner's own application is `api_client_route_call`.
  A client whose application is not resolved (a fixture it cannot read or that
  builds on another fixture, an unresolved, dotted or called application name
  such as a factory, a rebound name, a router an application includes under
  another name, a decorator on a receiver the adapter does not recognise) that
  still calls the route's path and verb is `api_client_route_unidentified_app`
  (2, reach only, never an oracle) and reads as the static limit
  `missing_import_graph`, not as a gap or a credit (#10110). When the
  edited line is the handler's `return` of a changed dict literal, an
  `api_client_route_call` test can observe it through the response: the
  test binds one name once, to a call of an accepted verb on a client over
  the owner's own application with a first argument the route accepts, and
  an exact assertion (`assert` with one `==`, or `self.assertEqual` with two
  plain arguments) compares that name's `.json()` with one quoted key
  subscript against the other side, and that key is one the edit changed
  (an unchanged sibling field, or a changed key only on the expected side,
  is not). The other side must be a literal (numbers, strings without escapes, `True`,
  `False`, `None`, and lists or tuples of them; a dict is refused): a name, call or
  attribute may carry the route's own response. A test with a `match`
  statement, a walrus, a `.json` that is not called at once, a `setattr`, a
  `._content` access or a quoted `json` grants no credit, and the bound name
  may be used only in its one assignment and through attribute reads (a loop
  or `with` target in any spacing, an argument or an attribute write
  refuses). The
  handler must not share a request with another route of the workspace
  (verbs that can meet and paths that can match one request, a segment
  holding any parameter matching anything; dispatch order is not read), nor
  a FastAPI docs route installed before any user route (`/openapi.json`,
  `/docs`, `/docs/oauth2-redirect`, `/redoc`). The
  credit is off for the whole run when any file was not read or a changed
  file did not parse, any owner has a dynamic route decorator, the route
  decorator lines of the read sources (test files included, counting the
  same verbs the owners record, `websocket` among them) outnumber or
  undercount the routes the owners record, a route call is applied directly
  (`app.get("/p")(view)`, on one line or several), a route method is used
  without being called (`partial(app.get, "/p")`), a route call is bound to
  a name that is later called or used as a decorator, or wrapped in
  parentheses or a line continuation on an assignment's right side
  (comments are not read; an unclosed call is opaque), or any source has
  custom docs or schema URLs (`openapi_url`, `docs_url`, `redoc_url`) or a
  `**` unpack in call arguments (which may pass such an option under a name
  the source does not spell; markers are matched with and without comments),
  or has an exception
  handler, middleware, a request hook, `dependency_overrides`, a custom
  route class, an imperative or declarative route registration, a router
  or blueprint inclusion, a mount, a `:path` catch-all, a route object
  (`Route(...)`, `APIRoute` as a value or base, `routes += [...]`), a route
  verb named as a string argument (`getattr(app, "get")`), or a patch of
  the `json` attribute or a response class (`"json"` or `"….json"` argument,
  `.json = ...`, `__class__`). A changed key
  whose old and new values may give one JSON body to a Python comparison
  (either quote style; numbers or `+ - * / // % **` expressions of one
  value under Python's precedence, every step below 2^53, `//`, `%` and `**`
  evaluated only on integral operands (a non-negative integral exponent;
  `7.0 // 2` is evaluated, `3.3 // 0.3` is not), with `True`/`False` as 1/0, integers compared exactly; lists of
  such values, one value per element) or whose value is not established as a
  literal (a tuple, a dict, a name, a subscript, two tokens in one element, a
  prefixed, escaped or adjacent string, a float at or past 2^53), and every
  key when the old dict has a duplicate key or a `**` unpack (Python keeps
  the last duplicate), is not a changed key for this read, and the run
  needs the old line (repo mode, which has none, never earns it). The handler must return its body as is:
  every decorator is a static route decorator whose keywords cannot reshape
  the body (no `response_model` or `response_class`), there is no return
  annotation other than a bare `dict` (FastAPI reads one as a response
  model), and the function has exactly one `return`, of a dict literal
  whose keys are distinct string literals (no `**` unpack), and no `yield`
  or `raise` (a raised error answers with its own body). A
  changed `detail` key never earns this credit, because `detail` is the key
  of FastAPI's `HTTPException` and validation (422) error bodies. A
  whole-body comparison (`response.json() == {...}`) earns the credit only
  when the expected side is a dict literal of plain `"key": literal`
  entries with distinct keys and no `**` unpack that holds every changed
  key at the value the old `return` gave it (`{"total": 190, "count": 3}`
  before `200 - 10` became `200 - 5`); an error body the changed `return`
  never produced does not carry the handler's own changed field and value.
  Such a read skips only the textual changed-element gate (#1290), which
  would read `client.get("/x")` as a sibling-key `.get`; every other gate
  still applies. The response may also be the owner's route called inline,
  `client.get("/price").json()`: one string-literal path argument, no
  keywords, a known test client receiver of the owner's own application
  and a verb and path the route accepts (#14149). Another key, a whole body
  without a changed key or with another value, a rebound response, an
  inline call with other arguments, an expression around the read, another
  route or verb, an unidentified or rival application, or an inequality
  grants no credit (`strong_oracle_observes_route_response`, #13869).
  A handler annotated `-> dict` keeps the credit only while no read
  source may rebind `dict`, which the annotation would then name as a
  response model; this withdraws only those handlers' credit, never an
  unannotated handler's. The scan reads lexer tokens, so strings, comments,
  brackets and one-line suites cannot hide a statement, and a `dict` token
  counts as a read only after `->`, after a `:` inside brackets outside a
  `case` pattern, or before a call's `(` not after `def` or `class`. A
  source that does not lex, a star import, a non-ASCII name, a string
  holding the word `dict` or a writer name, any f-string (its braces are not
  read), a name that runs code or resolves a dotted target held in a string
  (`patch`, `timeit`, `pdb`, `doctest`, `InteractiveConsole`,
  `resolve_name`), or a name that can reach or write a namespace without
  spelling the bound name (`globals`, `vars`, `__dict__`, `getattr`,
  `setattr`, `exec`, `sys.modules`, frame or function globals, `gc`
  referents, the builtins) also withdraws it. Python startup hooks outside
  the workspace, such as `sitecustomize` or installed plugins, are not read.
- R4: `construct_call` (4, eligible): a `__call__` owner invoked as
  `Class(...)(...)`;
- R5: `local_binding` (4, eligible): a `__call__` owner invoked through
  one `x = Class(...)` bound once;
- R5a: `property_read` (4, eligible): a plain builtin `@property` owner
  read as `Class(...).<name>` or through one `x = Class(...)` bound once
  (Decision 10);
- R6: otherwise the test must reference the owner (RIPR-SPEC-0028), or
  the test is unrelated;
- R7: `same_stem` (3, heuristic), `test_name_similarity` (2, heuristic),
  `fixture_name` (1, heuristic).

For a method or class-method owner, an R1 or R2 relation supplies a suggested
repair target only when the test calls the changed owner's method on its class
or on an instance bound to it. A class name that the test module binds again
(`Stats = Other` after the import), or a module whose bindings cannot be
enumerated (a star import, a `globals()` write), supplies no such binding for
a local, `setUp` or fixture receiver. A same-named call can
remain a related row without a runnable repair target (#11058). When every
related test of a method owner is such a row, the next step does not ask to
strengthen "the existing related test": it says ripr cannot tie the related test's call to
the changed class (another receiver, or a test module whose bindings cannot be
enumerated) and asks for a test
that calls the owner's qualified name on its own class (#19943).

A method owner in a changed file gets no repair target at all when its method
or class may be replaced where it is imported. That holds when its own module,
or an `__init__.py` of a directory above it:

- writes an attribute named like the method, the class or any special method,
  on any receiver (`Cls.method = ..`, `self.method = ..`, `del Cls.method`,
  `mod.Cls = ..`, `Cls.__new__ = ..`, `Meta.__call__ = ..`); a descriptive
  dunder (`__name__`, `__doc__`, `__qualname__`, `__module__`,
  `__annotations__`, `__signature__`, `__wrapped__`) does not count;
- spells, as a whole word anywhere in the file, a writer of a namespace under
  a run-time name or a way to reach one (`setattr`, `__setattr__`, `delattr`,
  `__delattr__`, `__class__`, `__dict__`, `globals`, `locals`, `vars`, `exec`,
  `eval`, `modules`, `builtins`, `__builtins__`, `currentframe`, `f_globals`,
  `f_locals`, `mock`, `monkeypatch`, `import_module`, `__import__`, `runpy`,
  `exec_module`), or a walrus (`:=`); `eval` and `exec` written as an
  attribute (`model.eval()`) do not count, and `patch` is not a writer word
  (a mock patcher is imported through `mock`); a word in
  a comment or string counts; or
- holds a string literal equal to the method's name (`apply(Cls, "method")`,
  `TABLE = {"method": ..}`): the name between two matching quotes anywhere in
  the text (a comment counts), or adjacent literals that join to it; a bytes
  literal does not count;
- hands the class to a call of something it imports from a workspace module
  (`hook.apply(Cls)`, `register(model=Cls)`, `hook.registry().add(Cls)`), at
  any depth, a parameter annotation or default, an `except` clause's type
  and a `case` guard included: the
  callee starts from the imported name, and an argument mentions the class's
  name or an alias of it, alone or at the end of a dotted path (`apply(Cls())`
  and `apply(shop.Cls)` count); after a star import of a workspace module
  every callee counts; or
- cannot be read as Python.

A loop target of a comprehension counts as a write (`[0 for Cls.method in
rows]`).

It also holds when workspace code builds the class. The class, and each base
class a workspace module defines (followed through imports and re-exports;
eight class levels are read, and a deeper chain refuses), must be bound
exactly once (a star import in the module counts as a second binding of
every name, so it refuses) and defined at module level, in a class body or under an `if` or
`try` of either; take no class keyword (`metaclass=`); define none of
`__new__`, `__getattribute__` and `__init_subclass__`; and carry only
decorators that are a name, an attribute of a name or a call of either, where
the name is bound once in the module, by a top-level import of a module
outside the workspace (`@dataclass`, `@attr.s(..)`). A decorator imported
from a workspace module refuses, and so does a workspace base class whose
import cannot be followed to one file or whose module writes a special method
or the base's name as an attribute. A write to an attribute named like an
accepted decorator (`helper.register = ..`) refuses too. A base the module
never binds is a builtin (`Exception`, `dict`) and is not a route (a star
import, or a parameter of that name anywhere in the module, counts as a
binding, so it refuses). A base that is not a
name, an attribute of a name imported from outside the workspace or a
subscript of either refuses. The method must be bound exactly once in the
class namespace (function bodies are not entered, so a parameter or local of
that name is fine; `@overload` stubs before the definition, `async` ones
too, are not counted).
A test that builds the class may otherwise run a replacement instead of the
changed code.

It holds as well when another workspace file that runs on that import can
reach the method. Those files are the ones the import statements name, to any
depth and inside function bodies too, with the `__init__.py` files above each
(an absolute import is looked up from every directory above the importing
file). Such a file refuses when it writes an attribute named like the method
or the class on any receiver (`shop.Cls = ..`), when it names the class and
writes any special method that is not a descriptive dunder, on any receiver
(`shop.Cls.__new__ = ..`), or when it spells one of the writer words above
together with the method's name, the class's name, the owner module's name or a way to
reach every loaded class (`modules`, `gc`, `__subclasses__`). A writer word
alone in such a file refuses nothing, and `modules` counts there only beside
a different writer word.

A write that only passes through the class (`Cls.label = ..`) leaves the
method in place and keeps the target. The reader goes by what these files
spell. Not read: what a callee does with a class or a name it is handed or
finds at run time, whether the callee is workspace code or not (a helper that
walks frames or takes the method's name from a table, an imported module whose
import-time code or special methods do the same; #19982), what a decorator or
a base class from outside the workspace does, a workspace callee reached
through another name (`run = apply; run(Cls)`), what `__init__` hands the new
instance to, a file that only a test, a
`conftest.py` or an entry point imports, a workspace file no import statement
names (a submodule loaded through `__all__`, `runpy`) or that does not parse,
and a method defined under an `if` in its class body (it is not extracted as a method owner). The finding stays `weakly_exposed`, and its next
step says the replacement cannot be ruled out instead of naming a test to
strengthen (#19942).

For that repair target only, the receiver may also be a declared or derived
binding: a local annotated once with the class (`t: Target = ...`), a module
global bound once to a construction of it (`SUBJECT = Target()`), an instance
of a module class whose only base is the class and that does not define the
method, or an instance built by a classmethod of the class whose every return
is `cls(...)`. Each name must be bound once and not shadowed by the test:
a tuple, list, chained or one-line assignment counts, and so does a `for`
target list (a comprehension's included), a `with` or `except` `as` clause,
an `import` list or a `case` pattern that spells the name, or one that
continues on a later line. A local bound to a construction must hold the call itself, with
nothing after its closing bracket (`Target.make(1) if flag else Rival()` and
`Sub().child` are not read). An annotation is taken as declared: the assigned
value is not read beyond rejecting a construction of another class
(`t: Target = Rival()`), a callee other than the class's own constructors
with a whole word that names a test double (`mock`, `spec`, `stub`, `fake`,
`patch`) and a value whose first line leaves a bracket open or ends in a
comma or backslash. A test
file that assigns an attribute named like the method gets no repair target
through these shapes, and one that assigns an attribute named like a
constructor classmethod gets none through that classmethod. A write to a
double-underscore attribute in the test file, a fixture or hook that
substitutes the owner, and another file's write to the test module's global,
subclass or class name also close these shapes. These bindings are
not evidence for an `exposed` classification, which keeps its narrower
receiver rule. An unannotated factory, a loop element and a classmethod of
another class stay unbound. A classmethod is a constructor for this reader only
when it is the one non-async, non-generator definition decorated with exactly
`@classmethod`, its body ends in a top-level `return cls(...)`, and every `return`
in its own scope is `cls(...)` on an unrebound `cls`. A body that ends in an
`if`/`else` (even with both arms returning `cls(...)`), a `raise` or a nested
`def`, or can run off its end, is not read (#18811). The factory name must also
be bound once in the class body: `make = Rival` or `del make` beside it removes
it, as does a walrus in a class-body statement or `if`/`while` test. A
construction is read by call syntax (`Rival ()` counts, a string argument does
not), and `Target[int]()` counts as a construction of `Target`; a generic
construction is read only when the subscript is one-line type-looking text, and
an f-string or triple-quoted value declines. A module global or subclass whose
class name the test body imports or binds again, and a receiver name a nested
`def` or `lambda` takes as a parameter (a nested signature containing a string
or comment declines), get no card; the bound-receiver reader's direct
bound-local call pattern in the shared classification reader drops the latter
too.

This order is the existing behavior and is normative. A callable passed
by name, as in `self.assertRaisesRegex(E, r, f, '')` or
`pytest.raises(E, f, '')`, is a reference without a recognized call
shape, so it reaches R7 only. That is what RIPR-SPEC-0028 prescribes:
a test relates "only when the test references the owner", proximity
"only rank[s] a test that already references the owner without a
recognized call shape", and heuristic links "must not promote unrelated
assertions to strong revealability". Its "token-aware" direct call rule
does not make a callable argument a call. Rules 7 and 13 change what R1
admits.

7. **A rival import does not relate.** A bare `name(` does not relate a
   free-function owner when the test file binds `name` only by
   `from M import name` (or `as name`) and `M` resolves to another
   workspace module that defines `name`, under the RIPR-SPEC-0028 module
   identity rules. That import is a local binding for the reference check
   of R6. A bare call with no import of the name keeps R1.
   A bare call of a builtin name is the builtin (#17858): a bare `name(`
   does not relate a free-function owner in another file, by R1 or by the
   reference and proximity rules after it, when `name` is a Python builtin
   (`sum`, `all`, `len`, ...) and the test module binds it nowhere: no
   import under that name or alias, no star import, no module, global or
   test-body rebinding, and no module the scan could not read. A dotted
   call through an imported module (`pkg.sum(`) and a bound name keep
   their relation. Pinned by
   `python_builtin_call_not_module_function` and its control
   `python_builtin_named_function_imported_control`.

### Static limits

The first match wins; any limit gives `static_unknown` with reach and
observe read from the relations and infection and propagation `unknown`.
This order is the existing behavior and is normative:

- L1: `dynamic_dispatch` from the changed line;
- L2: `missing_import_graph` for `importlib.import_module(` or
  `__import__(`;
- L3: `metaprogramming` from the changed line;
- L4: `decorator_indirection` for a dynamic route decorator;
- L5: `decorator_indirection` for any owner decorator that is not
  transparent. Transparent are `staticmethod`, `classmethod`, the
  internal `async_def` marker, a static route decorator, a `click` or
  `typer` command, group, option, argument or callback decorator, and a
  `<receiver>.command` or `<receiver>.callback` decorator when the owner's
  module imports `typer` and binds that receiver. A plain builtin
  `@property` is not an indirection once its Decision 10 credit holds;
- L6: `mocked_module` from any related candidate, heuristic ones included;
- L7: `property_based_test`: an eligible candidate with a `given` or
  `example` decorator and no strong assertion;
  L6 and L7 limit their own rows, not an independent one. When an
  eligible candidate is neither substituting (L6) nor property-limited
  (L7), the finding is first read with the L6 and L7 siblings set aside
  and keeps that reading only when it is `exposed` (#13633, #17646). Any
  weaker reading falls back to the full read, where the siblings keep
  their limit. A sibling whose patch may outlive it (`.start(`) is never
  set aside;
- L8: `unresolved_pytest_fixture`: every eligible candidate is a
  pytest test that calls the owner and uses a non-auxiliary fixture in its
  body. The body starts after the colon that ends the test's signature, so
  a multi-line signature's parameter lines are not uses and a one-line body
  on the `def` line is (#10685). A direct `@pytest.mark.parametrize` argname is a value pytest
  supplies, not a fixture; a parametrize mark does not resolve the test's
  other fixtures, and an `indirect=` argname is a fixture (#9619). An
  argname whose `indirect=` value the read cannot settle (`indirect=IND`, a
  computed list, a non-boolean constant) makes no fixture edge
  (RIPR-SPEC-0028) but still counts here; only literal `False` or a
  literal list or tuple of strings that omits it (an empty one included)
  leaves the argname a direct value (#10685). A mark pytest refuses at
  collection (`indirect=None`, a literal `indirect` list naming a name the
  mark does not parametrize, an argname parametrized twice within one mark,
  across stacked marks, or by the test's class or a local ancestor and the
  test) makes the whole test uncollectible: every argname of every mark on
  it is unsettled, a healthy sibling's routed fixture included, and the test
  carries the `pytest.mark.parametrize(collection error)` activation control,
  so it lends no credit through assertions, boundary inputs or fixtures
  (#10867). `indirect` is read from the
  keyword or the third positional argument; a `*args` or `**kwargs` splat in
  the mark leaves every argname unsettled. The mark is pytest's own when its
  root resolves through the imports in effect at the definition
  (`import pytest as pt`, `from pytest import mark as m`) or, with no import
  binding the root, is spelled `pytest.mark.parametrize` or
  `mark.parametrize`. An import root counts only when the module binds it
  exactly once (that import) and the enclosing class body does not bind
  it, and the module has no dynamic writer (`setattr`, `globals()`,
  `patch`). A writer name that only appears in an `import` statement
  (`from unittest.mock import patch`) is not a write; an aliased import, a
  call or a decorator using it still is (#11102). `patch` counts as a writer only when it can be mock's: an import binds the name, a star import may, or the module names `mock`, `mocker` or a dynamic importer; a `patch` that is only a parameter, `def`, attribute or dict key (`version.patch`) writes nothing, so it no longer makes the module opaque (#18112). An import after a suite colon on the same line (`if True: from helpers import patch`) binds the name too (#18337). So does a `patch`
  read off a name an import binds, or off a name bound from such a name:
  `helpers.patch(...)` after `import helpers`, `h.patch(...)` after
  `import helpers as h` or `h = helpers`, and `getattr(helpers, "patch")(...)`
  all keep `patch` a writer, because `helpers` may re-export mock's. An operand
  such as `version.patch == 0` neither calls nor stores it and does not count.
  Off any receiver, a call on a dotted target (`m.patch("demo.LIMIT", 5)`) and
  `m.patch.object(...)`, `.dict(...)` or `.multiple(...)` also keep it a writer.
  A module that arrives as a value is not followed, so `m.patch(TARGET, 5)`, with
  `m` passed in and the target held in a name, is still missed (#18337). A writer inside a `test*` body or an
  undecorated module-level helper does not count, because such a body runs only
  when something calls it, after the decorators were applied; a module that
  names that function outside a `test*` or helper body (a call at import, an
  alias, an argument, a decorator; a name only another unreferenced body
  mentions does not count) keeps its writers (#11018, #11144). A canonical spelling whose root is not pinned that way
  (another library's `mark`, a rebound or class-local root) leaves every
  argname unsettled. A bare decorator name (`@cases`), the mark's callee
  (`parametrize = pytest.mark.parametrize`), argnames and `indirect` may
  each be one module-scope `NAME = <value>` binding that nothing in the
  module rebinds, bound before the test and not shadowed by the enclosing
  class body; argnames and `indirect` read through a name only a constant
  or a tuple, since a module list may be changed in place before
  collection. Any other name leaves the mark unread, so its argnames count
  as fixtures (#10685). A fixture is resolved, and does not
  count, when it hands a module-level test a fresh literal-built instance
  of a method owner's class (#9619, `py-fixtures-deposit`). The fixture
  is a single argument-free fixture decorator (`@pytest.fixture`,
  `@fixture`, an imported alias or `@pytest_asyncio.fixture`: function
  scope, no `params=`, no `autouse=`) on a def with no
  parameters whose body is an optional docstring and
  `return C(<literals>)`. A coroutine def counts only under
  `@pytest_asyncio.fixture` (with a plain `import pytest_asyncio` as the
  file's only binding of that name) or a `fixture` alias imported from
  `pytest_asyncio` and not rebound before the def: that plugin awaits it
  and hands the test its returned value, while plain `pytest.fixture`
  hands a strict-mode test the un-awaited coroutine (#14803). A prior
  reachable `if` arm that can rebind the alias withholds this credit.
  A dead arm or a read in the condition preserves the provider. A delete
  or an unanalysed compound statement (such as `try`, `for` or `with`)
  mentioning the alias also withholds credit (#14846).
  `C` is the owner's class imported under its own
  name from the owner's module or from a package whose `__init__.py`
  re-exports that class (RIPR-SPEC-0028's bounded chain, #15967), and the
  fixture's file binds neither the
  fixture name nor `C` a second time. The test takes the fixture as a
  parameter without a default, does not rebind it, and carries no
  decorator other than a pytest mark. In its scope (the test's module and
  every `conftest.py` up its chain): every chain conftest that exists was
  read and parsed; no other fixture, renamed `name=` fixture (decorators
  included) or top-level compound statement spells the fixture name; no
  file but the fixture's own binds the name by import or assignment;
  every `from` import comes from the owner's module, a package that
  re-exports the owner's class, pytest, or a module that can bring no
  fixture (#15967): a non-star import of a standard-library module, or
  of a workspace module (a relative import is read as the module it
  resolves to) whose import closure (at most 256 modules, with the
  `__init__.py` of every parent package that loading them runs) defines
  no fixture, has no star import or other opaque construct, and imports
  only workspace or standard-library modules (never pytest or a
  conftest). An import that resolves to no workspace file and is not
  standard library, such a module anywhere in the closure, and a
  standard-library name a workspace file also answers to whose closure
  has one of these hazards keep the limit; and no file
  star-imports, declares `pytest_plugins` or `pytestmark`, defines a
  `pytest_*` hook, has a fixture that walks the request (`getfixturevalue`,
  `fixturenames`, `funcargs`, `node`) or rebinds a name with `global`.
  The fixture parameter then counts as a receiver bound to the owner class.
  Two of these refusals are narrowed (#23798). Another fixture that spells
  the fixture name does not keep the limit when it runs only on request: it
  is not `autouse`, carries no other decorator, no `name=` and no
  `**options`, does not
  bear the name of a fixture pytest provides (`tmp_path_factory`,
  `monkeypatch`, ...), is not spelled in the fixture's own body, in another
  fixture's body in any file of the workspace or in the module-level text
  of a scope file, and the test (module-level, undecorated) does not spell
  it. Every other scope rule still holds, and a pytest inifile at or above
  the test that spells `usefixtures` or a `-p module` option keeps the
  limit, and so does a file read for fixtures that spells
  `getfixturevalue`, `fixturenames`, `funcargs`, `_fixturemanager`,
  `_get_active_fixturedef`, `_arg2fixturedefs`, `_fixtureinfo` or
  `getattr(request` anywhere: a plain helper can ask for a fixture by a name no fixture body
  shows. This applies to each
  fixture shape this limit resolves. A test module that names a dynamic
  namespace writer does not keep the limit for a literal owner fixture of
  another file when the file, with the following two forms blanked, names
  no writer at all, and each blanked form sits in the body of a top-level
  `def` the file spells once: a `monkeypatch.setattr`, `delattr`,
  `setitem` or `delitem` call on the function's own `monkeypatch` parameter,
  which has no default and no second binding (a nested `def`, a `lambda`,
  a `for` target or an assignment in the body that names `monkeypatch`
  keeps the limit),
  where no workspace fixture or scope binding is named `monkeypatch`
  (pytest undoes it at teardown), and the statement
  `assert "name" in dotted.name.__dict__` (or `not in`). A patched object
  whose own setter writes elsewhere, and a nested function that escapes
  the test, are not read. Under either narrowed
  reading, an edit where the old and the new line differ only in the
  content of string literals (an f-string counts whole) reads at most
  `weakly_exposed` when the line belongs to the arguments of a `raise`, to
  the message of an `assert`, or to an assignment whose name the owner
  reads only in those places (the name is spelled nowhere else in the
  owner but as the target of a plain assignment). The hold stands down when the
  finding reads `exposed` over its related tests with each fixture read as
  it was without the two narrowed readings, so credit a test earns another
  way stays (a test whose narrowed fixture has literal `params=` rows is left out of
  that reading). It also stands down when a related test whose body
  spells `raises`, `except`, `caplog`, `capsys`, `capfd` or `warns` spells,
  on a line that reads caught or captured text (`match`, `str(`, `repr(`,
  `.args`, `.message`, `.value`, `.out`, `.err` or a capture fixture) and
  neither calls the owner by name nor
  opens a `for` loop, a literal that one version of the text
  contains and the other does not or a literal that holds one version (of
  four characters or more) and not the other, or spells a `match=` pattern
  that reads the two versions differently, or a triple-quoted line that
  holds the old text. A message name spelled in the text of a string literal
  (outside an f-string's replacement fields) is no read of it, and `name += ...` continues the message. Tests rarely check message
  text (#23803), and the readings that decide whether one does are not yet
  sound for receivers that arrive through a fixture. A triple-quoted or
  backslash-continued literal on the changed line is not held.
  A fixture is also resolved when its literal `params=` rows reach the
  test through `request.param` (#9619, `py-fixtures-fee-boundary`): its
  only decorator is the fixture decorator with keyword `params=` (a list
  or tuple whose rows are scalar literals or tuples of scalar literals)
  and at most a literal `ids=` list of strings, one per row; the def takes exactly
  `request` and its body is an optional docstring and
  `return request.param`; the fixture's file binds its name once and the
  scope rules above hold (without the owner-module import rule: tuple and
  scalar rows are immutable, so an imported fixture cannot change them).
  The test is a module-level pytest test with no parametrize mark, no
  Hypothesis inputs and no decorator other than a pytest mark; it takes
  the fixture as a parameter without a default, and its first statement
  after a docstring is `name = fixture` or `a, b = fixture` with distinct
  names that are not parameters and every row of the target's arity. No
  later statement names the fixture, rebinds a target name or defines a
  nested scope. The test then reads as `@pytest.mark.parametrize` over the
  target names with the rows as cases, and the unpack is not a rebinding.
  A fixture is also resolved when it is an inert test tool (#11016, a
  `click.testing.CliRunner` fixture such as pallets/click's `runner`): its
  only decorator is `@pytest.fixture` or `@pytest.fixture(scope="function")`,
  the def is synchronous and takes nothing or a lone `request` it does not
  read, and its body is an optional docstring and `return CliRunner(<literals>)`
  with `CliRunner` imported by an absolute, unaliased `from click.testing`
  (or `typer.testing`) import and bound once. The test is a module-level
  pytest test that takes the fixture without a default, does not rebind it,
  and carries no decorator other than a pytest mark. The scope rules above
  hold, and in addition no scope file or workspace module it imports (plain
  or `from`, followed through the modules those import) uses `CliRunner`
  other than to import or construct it (`CliRunner.invoke = fake`,
  `setattr(CliRunner, ...)`, an alias, or a patch string naming it), and no
  such module spells the fixture in a fixture or
  compound statement or is opaque. The runner only invokes commands, so it
  hides no discriminator or expected value.
  Any other shape keeps the limit; a third-party plugin fixture outside
  the workspace is not visible to this read;
- L9: `opaque_custom_assertion_helper`: an eligible candidate has a
  custom helper assertion and no eligible candidate has a strong assertion;
- L10: `missing_import_graph` for a changed line that uses a name the
  owner's own module imports (mock constructors and the click, typer and
  `sys` output calls are exempt, including `print(..., file=sys.stderr)`
  and `file=sys.stdout`, `py-fixtures-warning-stderr`; so is a call of a
  pure standard function bound by `from keyword import iskeyword` or
  `issoftkeyword`, or `from typing import cast` or `typing_extensions`,
  when the line uses that name in no other way, #21212);
- L11: `unsupported_syntax` for `lambda`;
- L12: the implicit dunder dispatch limit (RIPR-SPEC-0028), then
  `python_transitive_reach_unresolved` on `no_static_path`
  (RIPR-SPEC-0201), or as `static_unknown` for a top-level function whose
  caller walk a bound stopped (RIPR-SPEC-0028, #18927).

8. **Detection is token-shaped.** Every line check above reads tokens
   outside string literals and comments, never raw substrings:
   - `getattr`, `setattr` and `type` count only as a call of that bare
     name: the character before is not an identifier character or `.`,
     and `(` follows after optional spaces (the existing
     `contains_python_call_shape`). `content_type(x)`, `my_getattr(x)`
     and `x.type(1)` do not count; `getattr (o, n)` now counts.
   - a subscript call counts when `]` is followed by `(` outside strings.
   - `__getattr__` counts as a whole identifier.
   - `lambda` counts as a keyword token followed by a space, `:` or `(`.
     On a plain line (no `{`, backslash or triple quote) a `lambda` inside
     a string or comment does not count; on any other line it counts,
     because an f-string expression or a multi-line string edge can run
     it. `lambda: 0`, missed before, counts.
   - an import alias counts at an identifier boundary: the character
     before is not an identifier character or `.`, and `(` or `.`
     follows. `pos.x` does not match alias `os`, and `score(` does not
     match alias `re`.
   - `mocked_module` body calls count for `patch(`, `patch.object(` and
     `patch.multiple(` at an identifier boundary, except an HTTP request:
     a receiver that is `client`, `test_client`, `api_client`,
     `async_client`, `session`, `requests` or `httpx` (alone or after
     `self.`), in a test whose body and imports never mention a mock. Any
     other receiver, and any test that mentions a mock, keeps the limit
     (fail closed). The `monkeypatch` forms and decorator rule are
     unchanged.
   - `mocked_module` does not apply to a test whose every substitution is
     `with patch("<dotted.target>", return_value=<nonzero int or str literal>):`
     (`patch` bound once, from `unittest.mock`/`mock`, or `mock.patch`),
     when the test is a plain function (no decorators, defaults or
     `*args`) whose statements are only `assert <expr>`, `name = <expr>`
     and such `with` blocks of those, with expressions made of names,
     constants, operators and calls of the owner or a safe builtin (a
     `;`, a chained, attribute or subscript assignment, a helper call, a
     nested def or a default argument is not plain, so none can rebind
     names behind the patch), and the changed line, old and new, is one `return` of an f-string or `+`/`-` expression
     over names, int and string literals, the substituted zero-argument
     call (`time.time()` or `time()`) and `int(<that call>)`. The call
     appears exactly once on each side, with the same sign and the same
     `int(...)` wrapping, so the expression is `s*v + K` and an edit that
     changes `K` changes the value the assertion pins, as it would without
     the patch. With more than one call, or a changed sign, a collision at
     the fixed value (`v + v` against `v - v + 2` at `v = 1`) hides the
     edit. Products, divisions, `%`, `max`/`min`, indexing, comparisons,
     branches, other calls, an assignment on the changed line, and a zero,
     float, bool or `None` stand-in keep the limit. The patched name must
     appear in the owner only on the changed line, and the owner and its
     class must not be a segment of the target. A patch decorator,
     `patch.object`, an `as` binding, `side_effect`, `autospec`, a
     non-literal `return_value`, another mock name in the body, or an
     edit to the patched call's arguments keeps the limit. The substituted
     calls are not read as unresolved imports (`time.time()`).
   - `mocked_module` also applies when the assertion that would credit the
     edit sits in a test whose body replaces the changed owner itself, so
     it reads the stand-in (#17969). It only takes that credit away: a
     finding another rule already keeps off `exposed`, such as a method
     replaced on its receiver, keeps its class. The forms are: a
     statement that assigns an attribute spelled like the owner
     (`a.make = ...`, `A.make = ...`; for a module function only through a
     name the test imports, `m.price = ...`, since `item.price = 3` on a
     data object replaces nothing); a `setattr(` or `__setattr__(` call on any receiver
     (builtin, a `monkeypatch` fixture under another name,
     `MonkeyPatch.context()`) whose arguments spell the owner's name as a
     string; a store into `__dict__["<owner>"]`; and a call of `patch`
     imported from a mock module under another name. An owner decorated
     `@property`, `@<name>.setter` or `@<name>.deleter` is excluded from
     the three store forms, because the store runs the owner. Not read: a
     helper that performs the substitution for the test, and a store whose
     attribute name is computed.
   - `mocked_module` also applies when code the test does not spell runs
     around it and substitutes: an autouse fixture in the test's module,
     its class or a `conftest.py` up the directory chain; a fixture the
     test names as a parameter or a `usefixtures` mark names (test, class or
     `pytestmark`), and every fixture those request; a `setUp` or
     `setup_method` hook or a patch decorator of the test's class, a
     module setup hook, a `pytest_*` hook, or top-level code of the test's
     module or a chain conftest. Substitution means the body forms above
     plus a builtin `setattr(` call, `patch.dict(`, `sys.modules`,
     `reload(`, `__dict__` or an assignment to an attribute of an imported
     name. The read is a closed allow-list: it cannot prove a substitution's
     target unrelated to the owner, so any such form keeps the limit, while
     a fixture that uses none of them (data, `setenv`, `chdir`, `tmp_path`)
     and a patching fixture the test cannot reach keep their credit.
   - The same code is followed into the helpers of its own file (#22845):
     `self.<name>()`, `cls.<name>()`, a method of a named class, a function of
     the module, and a setup hook inherited from a class of the file, also
     through `super()`. A helper that patches a literal target, or stores an
     attribute of an imported module, keeps the limit only when the target is
     the owner, its class, its module, or a name the test itself uses. A helper
     that replaces what the owner depends on (`sys.platform`, `requests.get`)
     leaves the changed line running and the credit as it was. Any other
     substitution form in a helper keeps the limit. `setattr(self, ...)` stores a
     field and is no substitution. Code under `if __name__ == ...` and calls
     handed to `addCleanup` or `addfinalizer` are left out. So is a helper
     imported from another file.
   - A hook, a fixture, top-level code or such a helper that puts a function
     which compares nothing in the place of an assertion keeps the limit too
     (#22845): `<object>.assert... = lambda *args: None`, or
     `addTypeEqualityFunc` for a built-in value type. The function compares
     nothing when it is a lambda, a function of the file or a mock that calls
     nothing, asserts nothing and raises nothing.

   - The rules above that clear a patch in the test's own body (the literal
     stand-in, the replaced callee and the name the owner cannot reach) do not
     clear a fixture, hook or setup that substitutes around the test
     (#20841).
   - A fixture, a `pytest_*` hook, a module setup hook or top-level code
     whose only substitutions are `Imported.attr = value` stores does not
     keep the limit when the owner cannot reach any of them (#20401). The
     owner must be a function that runs only code of its own file, builtins
     and methods of builtin values, before and after the edit, called with
     literals. Every store must be
     on `sqlite3`, `socket`, `smtplib`, `ftplib` or `webbrowser`. Because a
     stored attribute can also decide whether the test runs (a fixture that
     skips when a connection fails), nothing else may read it: the test file,
     each conftest above it and the owner's file name the stored module only
     in its import, in the stores, and in a conftest's `real = sqlite3.connect`
     before the store. They import only the owner's module (the test file),
     `pytest` and standard library modules known not to use the stored ones.
     The test is a function outside a class that requests no fixture. A
     conftest that uses `request`, a skip, a plugin or a hook that selects or
     runs tests keeps the limit, as does a store on any other module.
   - A store counts alone, in a tuple, in a chain or annotated, as the target
     of a `for` or a `with`, also when the code imports the name itself
     (#21099). Where the store is in a form this limit did not read before
     #21099, it keeps the limit only when it may meet the owner before or after
     the edit (any name, when the old file cannot be rebuilt; only the
     new names, when the edit adds or renames the owner and the old file neither
     imports its name nor looks names up at run time): it stores on
     the owner's module a name that the owner, or a definition of its file the
     owner names, mentions; on a module the owner uses (for a standard library
     module, an attribute the owner names); on the test's module a name the
     test mentions; or on what runs every test (`sys.meta_path`,
     `builtins.__import__`, `runtest`). A changed `sys.path`, a second name
     for the module (`u = utils`) and a store in a helper of another file are not
     followed.
   - When the limit stays because of a store, it names the file and line of
     the store.

   - `missing_import_graph` does not apply to an edit of one literal,
     `status_code` or `detail`, of a `raise HTTPException(...)` in a route
     handler when a request test pins its old or new value (#20407). The class
     is the one FastAPI or Starlette exports. The test sends one request, to
     that route, and an unconditional equality compares `status_code`,
     `json()["detail"]` or the whole `json()` body `{"detail": ...}` of its
     response with the value. Nothing else may answer the request with the
     pinned value: not the framework (400, 401, 403, 422 and the like), and
     no other production code that spells it, computes a status or a detail,
     mounts another application, or passes the request to a dependency from
     outside the workspace. The handler has no decorator but its routes and
     is defined at the top level of its module. No code gives the class
     another name or a subclass or edits the route table, and no test adds a
     handler, a middleware or a route to the application. The application is
     bound once, in the handler's module, to a plain `FastAPI(...)` or
     `APIRouter(...)`, and is used only in listed forms: route decorators,
     `include_router` of a workspace router, `add_middleware` and
     `add_exception_handler`, a test client, `uvicorn.run` and attributes
     that answer nothing. A middleware is one of the framework's that pass a
     status through, or a workspace `BaseHTTPMiddleware` or function that
     returns the response of `call_next` or one it constructs. It gives
     `call_next` the request it received and otherwise only reads its
     `client`, `cookies`, `headers`, `method`, `query_params`, `state` or
     `url`, because a changed `scope` leads to another route or to none. An
     exception handler's answers are held to the same reading. For a pinned
     404, which the
     framework also answers for a path without a route, the test file and the
     `conftest.py` files construct the framework's `TestClient`, or
     `httpx.AsyncClient`, over that application with no path in `base_url`,
     and only send requests with it. A library function that the handler
     calls and that answers the request by itself is not seen. Another
     handler of the same router is exempt when nothing names it and its path
     or method cannot match the request. The credited assertion is reported as
     a `module_value_read` of `status_code` or `detail`.

### Sink alignment

The credit branches are, in order: `direct` by owner identity token;
`direct` by a method call on a bound receiver; `alias`; `direct` through a
module-qualified call or a result local that is an asserted operand
(RIPR-SPEC-0028, #4567; for a coroutine owner the local may bind
`await f(..)` or `await(f(..))`, which hands back the value its body returned.
Balanced parentheses also preserve a synchronous result, as in
`result = (f(..))`; tuple construction and boolean fallbacks do not, #14803 and #14846); `direct` through a method owner's result
(`strong_oracle_observes_owner_method_result`, #17883): an exact equality
(`assert a == b` or a two-operand `assertEqual`, `assertListEqual`,
`assertTupleEqual`, `assertSequenceEqual`, `assertDictEqual` or
`assertMultiLineEqual` call; `assertCountEqual`, `assertItemsEqual` and
`assertSetEqual` ignore order or repeats and grant none) with exactly one side
that is, directly or under a sole-argument `list`, `tuple` or `str` (not
`set`, `frozenset` or `sorted`, which erase order or repeats, #18849), a call of the owner on a receiver bound to
the owner's class or a local whose every binding in the test is such a call.
A receiver is bound when it is a construction of the class as the test
imports it, also by calling a subscripted generic alias (`Cls[int]`); a call
of one of the class's own alternate constructors (`Cls.parse(..)`, a method
decorated with exactly `@classmethod` whose every `return` is `cls(..)` on
its unrebound first parameter); a local bound exactly once to either; or a
receiver the bound-receiver branch already accepts; or a call of a
module-level factory function of the class's own file (#18216): undecorated,
the file's only binding of its name and not rebound or attribute-assigned
there (a source module the namespace-writer scan reads as opaque binds
nothing; `patch` counts only where it can be mock's, so a source module that
imports it or `mock` and patches its own class is opaque, while `self.patch`
or a `patch` parameter is not), whose every `return` in its own scope
is a direct `Cls(..)` of that one top-level plain class, whose last statement
is a `return`, and which is neither a coroutine nor a generator nor binds the
class name itself, where that class lists no base and defines no `__new__`
(either may build another object) and the file assigns no attribute named like one of its methods (`Cls.bump = other`), imported by
the test through the owner's module identity
(`from m import make [as alias]` or `receiver.make`) with the spelling not
rebound in the test. A factory that returns another class, a subclass, a
cached or global instance, a local it mutated after construction, a call of
an alternate constructor, or that may return nothing on a path, binds
nothing; neither does a factory of another file or a package re-export. The
rest of the
assertion must not name the method or a result local again, so the expected
side is never the owner's own output. A receiver from any other function or
classmethod, a chained call on another call's result, an attribute of the
result, a dunder, coroutine or otherwise decorated owner, and a test that
rebinds the method, names it in a string or carries a `patch` decorator
grant no credit through this branch. The branch credits only a changed
predicate (an `if`, `elif` or `while` header whose arms return a value or bind
a name a `return` reads, a returned comparison, or a conditional assignment
to such a name) with no write effect, since the boundary and arm-activation
rules check its input: a dead local, a field write, output, a call on a
parameter and a changed value expression, which has no input check here,
grant none (#18849); `changed_sink_token` from the changed-line token
delta; `direct` through the channel a changed write reaches (rule 17);
else `orthogonal`. When the token delta is empty and the changed line is
control flow, the delta falls back to the line's tokens without the plain name
a function or method owner's line assigns (`code = 200 if ok else 503`): that
name is the owner's local, which no test reads, so `response.code` in an
assertion is another object's field (#17644). A name the owner's own
scope declares `global` is module state: an assertion credits it only through
a module spelling the test's own imports give (`app.status.code` after
`import app.status`). Another object's `response.code`, a test local rebinding
the module's name, and a `from app.status import code` copy do not observe
it, and `nonlocal` state, which no test can name, is not credited. The fallback also leaves out the
owner's parameter names: a test local or a pass-through field such as `e.doc`
for `self.doc = doc` matches a parameter name without observing which branch
ran (#17434). It leaves out every other name the owner's body binds in its own
scope too, such as a loop index: with `if idx == 0:` changed, `{"idx": 0}` in
the data of a test reads nothing of the owner (#22963). A body with a nested
function or class, or with bindings ripr cannot list, keeps those names. An
exact error-variant assertion still reads the parameter and local
names, because it observes whether the guarded raise fired; the argument-raise
gate (#18850) then checks the message it expects. For a changed method the fallback also needs a tie to its class: the
test calls the method on an object bound to the class, names the class, or
imports from its module. `Graph().stream({"mode": 0})` reads nothing of a
changed `if self.mode == 0:` in `Seq.stream` (#22966). An error assertion needs
no such tie. A changed plain local store
that the owner rebinds before any read (`code = 20` to `code = 21`, then
`code = 7` and `return {"stable": code}`) reaches no result, so no branch
that reads the call's result credits it (#18742). The proof is narrow and
fails open to the existing credit: the old and new lines store inert values
(one parameter name, one plain string, or literals where only numbers are
joined by `+ - *` and comparisons, never a keyword such as `yield` or
`await`) into the same name as
a statement of the owner's own body; the owner declares the name neither
`global` nor `nonlocal` and holds no `del`, no nested `def`, `class` or
`lambda`, no mention of `locals`, `vars`, `eval` or `exec`, and no multi-line
string; no bracket is open across lines at the changed line or the rebinding
(a keyword argument is not a store); and the
first later line that mentions the name (a `#` inside a string is not a
comment) rebinds it at the same depth, on one line, without reading it. Its
missing-check text says the changed value is replaced before it is read,
instead of asking for another assertion on the same output. A changed store
into an item or attribute of a parameter (`d["a"] = n` to `d["a"] = n + 1`), a
module-level object built by a literal, a name declared `global`, or a local
nothing later mentions reaches no result either when the owner does not read
the stored slot back, so it earns no result credit (#17962). The proof fails
open to the existing credit: the store is one one-line statement of the owner's
own body, both versions store to the same slot (or to two string keys of one
dict), neither value calls code, and an operator only one version applies has
number operands in every related call. An augmented store (`d["a"] += n`)
also needs the value it adds to to be a number, written by the owner or in the
object the test hands over, because `+=` on any other object may change it in
place under its other names. Every related test that runs the owner
must also be unable to see the store: it hands over an object it builds in
place and reads no more than other keys of it, or nothing after the call runs
code or names it. A test naming a same-module caller of the owner, a same-file
test helper that calls the owner, an object whose class intercepts the store or
is not read, or any other reader of the module object keeps the credit. Its missing-check text names the slot to read after the
call. The store may also stand in an `if`, `try` or `with` block of the owner
(#23208), but not in a loop or a nested function. A parameter the owner first gives an empty default (`d = d or {}`,
`if d is None: d = {}`) still counts as the parameter, and a local that only
`print(...)` statements read reaches no result, provided each name in two
different values holds a number, because printing any other object runs its
`__str__`. The owner may read another attribute or string key of the
parameter it stores into (`p.n = 2`, then `return p.x`) when it calls nothing
but `len` and `print` and the object is plain (#23264): a dict,
`SimpleNamespace` or `Mock` the test builds from literals, or a class of the
owner's module in which that attribute is no method or property and whose
methods never hand the object on (`Part(self)`), so that no value it holds
leads back to it. A changed `print(...)` under a
loop, a branch or a `with open(...)` block reaches none either when both
versions evaluate the same values and differ only in literal text, the owner's
module replaces no stream, and every call the owner makes, through the module's
own functions too, is a builtin, a listed standard module or a listed method of
strings, containers and files. For these two forms, every test that may run the
owner, directly or through a same-module caller, must use only names that
capture nothing: its own locals, builtins, `pytest`, `unittest`, those standard
modules, quiet definitions of the owner's module and same-file helpers read the
same way. A test file keeps the credit when it, or a test helper it imports,
reads any output (`capsys`, `stdout`, `subprocess`, a doctest) and it, or a
workspace file it imports, names the owner's module; imports are followed one
step. A file that starts a program (`subprocess`, `runpy`) names the module by
any package around it (`-m pkg`), or by a workspace script it spells. So does
an imported helper, a class of the test file, or setup
code around the test. A `print(...)` that runs on every call of an owner that
makes no other call keeps no credit through such an unknown name alone:
something has to show a capture. That is a capture spelled in the test or a
same-file helper, an unknown name from a test helper, `conftest.py` or test
file that spells one, or a `with` object the test checks whose maker ripr
cannot find in the workspace; a maker it can find is judged by the output words
of its file and of the test helpers that file imports. A `capsys` or `capfd` the
test never reads (`capsys.readouterr()` as a statement of its own) shows none.
A free-function owner's identity, delta-token and
effect-channel credit need module identity. An empty owner or changed-sink token
set does not itself establish observation. All owners, including `<module>` and
one-letter free functions, require an assertion that satisfies a credit branch
under rule 4. A genuine short-function output assertion can still credit the
existing module-identified call branch. For an exception assertion, which
compares no operand (rule 4), that branch reads the module-qualified owner call
in the assertion's `with` body or rule 13 callable instead of an asserted
operand, so `levels.parse("")` and an imported `parse("")` under the same
`pytest.raises(ValueError, match=...)` read alike (#14090). A body holding a
`lambda` or a nested `def`/`class` is not read, since the call may be deferred.
For a free-function owner, the owner-name, import-alias and changed-sink-token
branches likewise read only that body (or rule 13 callable): a name or token
spelled only in the item's `match=`, before the `with`, in the rule 14
comparison after it, or inside a body string or comment does not credit the
changed raise (#14267). Text this reader hides is only text: the replacement
field of an f-string is code, so the body reader sees a call spelled in
`f"{levels.parse('')}"`, and a `def ` or `class ` spelled inside a body string
defines nothing and defers no call (#14267 review).
An edit confined to the arguments of a one-line `raise Cls(...)` that keeps
`Cls` and its cause changes what the exception carries, not whether it is
raised or with which class. The changed-sink-token branch's fallback to every
token of a control-flow line therefore yields no token for it, for a method
and a free-function owner alike: `pytest.raises(TypeError)` spelling the
unchanged class, or a test local named like an owner parameter, does not
credit the edit (#20640). A test whose own call makes the owner raise is
credited through the owner-name branches as before.
With no crediting branch, a strong oracle
is `orthogonal`; without an admitted strong oracle alignment stays `unknown`.
This reverses the legacy no-token observing exception (#7526), which could
credit an unrelated strong assertion. Ordinary module-import links retain their
heuristic relation and do not gain oracle eligibility from this change.

The changed-sink-token branch credits a word only where the changed line and
the assertion use it alike (#21274). A name in the changed code is read by the
same name in the assertion's code, by a string that is that name
(`info["help"]`, `"config.port"`), or by a label in a printed value
(`"<Item count=2>"`, `'{"count": 2}'`). A word that stands only inside a string
of the changed line is read by an assertion that repeats the text
(`match="must be a URI"`) or three words of it in a row, or, when the string
is one name, by that name in the assertion's code. So a warning that says
`Content-Location` earns no credit from `headers["Content-Length"] == "12"`,
which passes whatever the warning says. The expressions of an f-string are code. An error assertion on a changed condition
keeps its word, because it reads which branch ran, and a line or an assertion
whose quotes do not close keeps the credit it had.

A field that a changed `return` only reads is an input of the method, not its
result (#22887). For `return self.spec + "!"`, `assert box.spec == "a"` earns no
credit when the test calls the method on that same `box`: it holds whatever the
method returns. The reader covers `self.x` and `cls.x` under operators,
comparisons, conditions, tuples, lists and f-strings. A field inside a call or a
subscript keeps the credit, because the call may change it. So does a field of
another object (`other = box.label()`, `other.spec`). The credit is withheld only
where the result cannot reach the object: the test builds the object once from a
class, uses it outside its checks only to run the method, and leaves the result
alone or puts it in a name that only checks read. A test that stores the result
(`box.spec = box.label()`), passes it on (`box.apply(box.label())`), changes it in
place (`box.label().append(2)`), or gets the object from a helper or fixture keeps
the credit.

No branch credits a changed constructor argument from a field it does not
decide (#21283). When the changed line is `ctx = Context("server")` or
`return Context("server")`, an assertion that compares only fields of the
result with literals earns no credit if each field it reads is set by a later
statement of the same block (`ctx.check_name = False`), or is filled by a class
of the same file from another argument or a constant. The function may only
build the object, set its fields and return it, and the test may only bind the
result and read its fields. The class has no base, hook, property of that name
or computed use of the changed argument, and the argument is a name or a
literal in both versions, or two expressions that call nothing and raise on the
same inputs (#23283). Where `+`, `-` or `*` on one side only makes that depend on
a number, every call of the test must pass one for that parameter. A
`NamedTuple`, a `namedtuple` whose fields are written out and a
`SimpleNamespace` keep each argument in the field of its name. Anything else
keeps the credit.

The changed-sink-token branch does not credit a changed method from the
same-named method of another class (#23094). `message = FileError("q").format_message()` with
`assert message == ".."` reads nothing of a changed `return self.message` in
`NoOption.format_message`, although the test spells `message`. This holds when
everything the assertion reads is a literal or the result of that method on an
object the test builds from a top-level class of the owner's file, imported
from that file or from a package that re-exports the changed class, and every
use of the method's name in the test is such a call. The class may not descend
from the changed one, its bases must be readable, and neither it nor a base may
name the changed class, a function that leads to it, or run the method, or a
value it was given, on another object. The credit also stays when the test
names the changed class, a subclass of it or such a function.

The two owner-name branches and the `alias` branch read the name only in
code (#19178). The contents of a plain string literal are data: a key or
value that merely spells the name (`labels["render"] == "string"`,
`name == "render"`) is not a reference to the owner. An f-string keeps its
contents, because its replacement fields are code. A keyword argument name
(`dict(render=...)`) names a parameter of the called function and is not a
reference. For the bound-receiver branch the method name must also stand as
an attribute (`.render`) or a call (`render(`); a same-named local
(`render == "string"`) is neither. An attribute read of that name is
judged like a call (#8247, #19180): `other.render == "string"` on a receiver
not bound to the owner class is another object's attribute, not the owner. An exception assertion's body-scoped
read (#14267) is unchanged.

A name, alias or changed-sink credit also requires that the asserted value can
depend on the owner's result (#6585). When every call of the owner in the
assertion sits inside a call that is not a known value-preserving wrapper
(`bool(x)`, `isinstance(x, t)`, a user helper such as `always_true(x)`, or an
expression callee such as `(f)(x)` or a subscripted callee), the finding is not
`exposed`. Value-preserving builtins (`str`, `len`, `sorted`, `round`, ...) and
grouping parentheses stay transparent. A receiver-qualified call (`other.parse(x)`)
is not counted as an owner call unless it is itself wrapped, so a foreign
same-named call neither supplies nor cancels the refusal. Pinned by the
`opaque_wrapper_*` and `value_preserving_wrapper_*` classify tests and the
`wrapped_call` unit table.

A whole-dict `==` on a changed dict-literal return also credits nothing when
the compared dict no longer holds the owner's value under a changed key
(#21905): a local bound to the result that the test writes or drops there
before the assertion (`r["size"] = 6`, `del r["size"]`,
`r.pop("size")`, `r.update(size=6)`, `r.update({"size": 6})`), or a compared
operand that puts its own value there (`{**f(2), "size": 6}`,
`f(2) | {"size": 6}`, `dict(f(2), size=6)`) or leaves the key out
(`{k: v for k, v in f(2).items() if k != "size"}` or `k not in (...)`).
An augmented write (`r["size"] += 1`) or a write whose value reads the local
(`r["size"] = r["size"] + 1`) still reads the owner's value. Only a key both
versions of the line spell, with only its value changed, is read; after a
renamed, added or dropped key the key names are what changed. Only a compared
side that carries the owner's value counts: an owner call in it, or a local
bound once to one, so `info(2) == {**BASE, "size": 5}` keeps its credit.
Writing or dropping a key that did not change, a write after the assertion, and
a key spelled before the `**` unpacking keep the earlier reading. The rule only
withholds. A comparison of the keys alone credits nothing either (#21906):
`list(..)`, `set(..)`, `frozenset(..)`, `sorted(..)` or `tuple(..)` of the
owner's dict or of its `.keys()`, or `.keys()` itself, where the dict is an
owner call or a local the test binds once, before the assertion, to an owner
call (`r = info(2)`). `.values()`, `.items()` and a local bound to anything
else keep the earlier reading. Pinned by the `key_overridden` unit table.

9. **A method owner's class token is not identity alone.** For a method
   or class-method owner, the class name in the assertion does not
   credit the identity branch. Such an owner credits `direct` only
   through the bound-receiver branch (`Cls.m(`, `Cls(...).m(`, or
   `v = Cls(...)` then `v.m(`, where `v` is assigned once; another
   construction of the class in the test, such as `expected = Cls(...)`,
   leaves that binding intact, #17495; `v` may be assigned more than once
   when every binding is a `v = Cls(...)` statement of the test function
   itself, with that call as the whole value: a binding under `if`, a loop,
   `with`, `try` or `match`, any other value or binding form of `v`, a
   parameter `v`, a body that binds `Cls`, a body with the letters
   `nonlocal` or `global`, a `;`, a line ending in `\`, or a control
   character or blank other than a space, a tab and a line feed (with its
   carriage return) anywhere, strings and comments included, or
   a construction that does not start its own line as `v = ...` leaves it
   unbound; such a rebuilt `v` fixes the
   class a `v.m(` call runs on, not one instance, so a read of state or an
   effect the call left on `v` still needs the single assignment, while the
   gates that withhold result credit for a changed print, file write,
   collaborator call or unread store count the rebuilt receiver's call as
   an owner call and never count a later mention of `v` as a read of it,
   #20533; an
   exact-value operand may also name a
   local the test binds once to the whole `<bound receiver>.m(...)` result,
   `r = Cls(...).m(x)` then `r["k"] == v`, #17650; the assertion must
   read `r` whole or through a key, index or attribute the changed line
   writes (a quoted key is a string, a decimal integer key is an integer,
   in a subscript store or a display alike, #19558, and no other key
   spelling is read; an attribute is never a string key of the same name,
   while a keyword argument is read as either, a bytes key `b"k"` is its
   own key, `r"k"` and `u"k"` spell `"k"`, and an f-string key is no key,
   #18742), or, for a changed condition, one
   its own branches store and no unconditional later store at the
   condition's depth overwrites: a header split across lines before its
   closing `):` (`if (status >= 500` / `):`) still reaches those branch
   stores, #19558, or, for a changed `name = ...`, one whose
   stored value reads `name` before a later rebinding of `name` that does
   not read `name` itself, or that the branches of a later condition naming
   `name` store, including when the read sits only on a continuation line
   of the store's parenthesized right-hand side, #19558, #18730, #18742. A
   wrapped value is read to its own end and no further (the bracket that
   closes it, the `,` that ends a display entry, or the end of its
   statement), so a later entry of the same display is another key's value;
   on its continuation lines only a load of the local counts, not a string
   literal that spells the name, an attribute (`self.mode`) or a call keyword
   (`dict(mode=1)`); and a wrapped store that a later plain store into the
   same key replaces before any exit selects nothing (#19881 review). A
   condition header's `:` is told from a lambda's by the `lambda` keyword
   alone, so a name such as `lambda_count` or a string holding those letters
   does not hide the branch stores. A key the changed line writes does not
   count when a later write replaces it before the owner can return: a
   later duplicate key in the same display, or a later plain
   `name[KEY] = ...` or `name.attr = ...` store into the name the changed
   statement builds or stores into, at a depth that runs on every path
   after it, whose value does not read that name, with no `return`,
   `raise`, `yield`, `break`, `continue` or other use of the name between
   them; when every key is replaced, no read of `r` counts, #19801; a key
   or keyword counts only at the top level of the result, so a change
   inside a nested display or a nested call's arguments selects the key
   that holds it, never a same-named key of the result, #18920;
   a read that goes on below that key, index or attribute
   (`r["outer"]["b"]`, `r.get("outer").get("b")`, `r.status.code`) must
   name, at every level, a member the changed line re-values inside a dict
   literal or keyword call that both versions of the line spell out, so a
   sibling member, a computed key or a value the line does not spell out
   withholds, while a method called on the member reads all of it, #19685;
   the test must not change `r` in place or pass it, positionally, starred
   or by keyword, to any call other than a bare read-only builtin such as
   `len` that neither the test nor its module rebinds, or a unittest
   `self.assertX` method, nor bind it to another name (`alias = r`, a tuple
   target, a walrus), #18706; every use of `r` is read from the parsed
   test body and must be a comparison operand, a truth test, a read-only
   key or attribute read, such an argument, a loop iterable, an f-string
   value or a bare expression, so `assert normalize((r))`,
   `normalize(payload=r)`, `alias = [r][0]`, a rebinding of `r`, a use
   inside a lambda, comprehension or nested scope, and any `match` with a
   case guard withhold, and a body that does not parse withholds, #18730,
   #18742; a value read out of `r` is part of `r`, so a mutating method or
   store through a read chain (`r.get("a").clear()`) withholds, and a name
   bound to such a read (`inner = r["a"]`) must itself only be read under
   these rules, followed three bindings deep; any other target for such a
   read, and a use of `r` the expression walk does not reach (a lambda
   default), withholds, #18742 (a read value passed to another call is
   not traced); and the assertion must follow the bind at the same
   indentation, inside nothing but `with` blocks that cannot skip their
   body, #17865; the assertion must read such a local exactly once and
   must not call the method itself, since `first == second`,
   `out["a"] == out["b"]` or `out == v.m(..)` compares two outputs of the
   same change, #18849; the
   class name must still be the imported one: a test
   module that rebinds it after the import (`Cls = Other`, a later
   `class Cls` or `def Cls`, a `global` write, a star import,
   `mod.Cls = Other`, or a `globals()`/`setattr` write that spells the
   name) binds no receiver, so the assertion is not credited `direct`
   through this branch, #19072; any string of the module, other than one
   that is a whole statement (a docstring), spells it for such a write, except that when every writer the module names spells its
   target as a plain literal (`setattr(x, "name", v)`,
   `setattr("path", v)`, the same `delattr` forms, `patch("path")`,
   `patch(target="path")`, `patch.object(x, "name")`; a `patch=`
   keyword label and a compared `.patch` field are no writers) or only reads `sys.modules[key].attribute`, a
   string that merely mentions the name does not: the name, or a dotted
   path holding it, is called (`"Cls(total=1)"`), follows `<` without closing it
   (`"<Cls []>"`, not `"<Cls>"`), is hyphenated to another word, or stands beside an
   all-lower-case word on its line (`"Cls is frozen"`), #22161; the target
   of a patch that ends with its test, such as `with patch("m.Cls.get")`,
   names only its last word, `get`, unless that is a special method, #23545), through
   `changed_sink_token` as today, or
   through rule 17 when the test calls the method on a local bound to its
   class. A method owner has no `alias` tokens: a class import alias is
   the class token again, so that branch no longer credits it (credit
   removed only).
   An assertion that reads the owner's result only through other members than
   the one the changed line stores earns no credit through any branch, for a
   function or a method, called inline or through a result local (#17865):
   `headers_for(500)["Content-Type"]` does not observe a changed
   `headers["Cache-Control"] = ..`. The proof fails open to the existing
   credit. Both versions of the line store to the same literal key or
   attribute of one local, and the new value cannot raise or call anything
   the old one did not. The local is a dict display, `dict(..)`,
   `SimpleNamespace(..)` or an instance of a same-file class with no base,
   property or attribute hook, and the undecorated owner mentions it only to
   build it, store literal members and return it bare, and does not name
   itself (a recursive call can read the stored member back). The test uses a
   result local nowhere but in its bind and its assertions, reads no dunder of
   the result (`__dict__`), and compares with no name taken from the result.
   Known limit: a property the test itself assigns to the class
   (`m.Out.c = property(..)`) is not read, so its credit is withheld. The missing-check text names the stored member.
   The bound-receiver credit reads the method's return value, so two shapes
   withhold it (#19409). A changed `self.<field>` store (`self.f = v`,
   `self.f += v`, `self.f: T = v`, `self.f[k] = v`, `self.f.g = v`, a tuple
   or list target holding one) is credited only when a read of
   `self.<field>` can reach the returned value: the read sits in a `return` or
   `yield` expression, or in the right side of the one assignment to a local
   name that such an expression reads (`t = self.total` then `return t`), or
   the owner returns `self` (alone or inside a tuple or list). When only a
   returned `self` carries the stored field, the assertion must read it as
   an attribute (`r.total`, `c.add(3).total`): comparing the returned
   receiver with itself (`r == c`, `c.add(3) is c`) passes on both versions
   and keeps the credit withheld (#19495 item 2). A read of
   `self.<member>` in that position counts as a read of the field when the
   owner's own class defines `<member>` once, as an exact `@property` read
   bare or an undecorated method called (`self.doubled()`), and the member's
   own `return` or `yield` expression reads `self.<field>` outside a nested
   def or lambda (#18908 pins `return self.average` over a property returning
   `self.total` as exposed). A member that reads the field only in a guard or
   a log call, a bare reference to a plain method, a static, class or cached
   member, and an inherited or conditionally defined member do not count. The `return`
   or `yield` (and, on the local path, the assignment) must start after the
   store in source order; a guard clause or earlier return
   (`if big: return self.total` before the store) cannot see it, nor can a
   read past a statement after the store that returns or raises on every
   path (`self.misses += 1` then `return False` inside an `if`, before a
   later `return self.total`) unless the read sits in the `finally` of a
   `try` holding the store, or the exit raises and the read sits in a
   handler of a `try` whose body holds the store, nor a read in an `except` handler of a `try`
   whose body runs nothing after the store. A read
   above the store in a loop body is not credited either, even where a later
   iteration could see the store: whether the loop iterates again after the
   store depends on exits anywhere after it, so the rule fails closed (an
   over-withhold). A store placed after a statement that returns or raises on
   every path (a `return`, `raise` or `assert False`, an `if` whose branches
   all exit, a `match` with an irrefutable case, a `with` or `try` around an
   exit, a `while True:` with no `break`) never runs and is withheld. A read in
   another branch of an `if` that holds the store (its `else` or an
   `elif`), another `case` of a `match`, or another handler or the `else`
   of a `try` does not carry either, since one call runs one of them. The
   statement holding the changed line decides whether it is a store, so a
   continuation line of a wrapped store (`self.total += (` / `amount * 3` /
   `)`) or a one-line `if x: self.f = v` is one too. The owner is
   parsed, so a mention in a string or comment, a read on any other line (a
   call argument, a branch condition), an augmented store of the field, and a
   flow through a second local or a rebound local (bound twice, by an
   augmented or non-plain target, a `for` or `with` header, an
   `except ... as` name, a `case` capture, or a walrus) do not count. The credit is
   then withheld: `self.total += amount * 2` before `return amount` is not
   observed by `assert ledger.add(3) == 3`, while `return self.total` keeps
   it, and a test that reads the field back is judged by the side-effect rule
   (17). A test that replaces the method on an object never runs the owner
   through that call, so its assertion earns no bound-receiver credit: the
   test body is parsed, and an assignment whose target holds `<recv>.<method>`
   (a plain, augmented, annotated, tuple, list or starred target), or a call
   whose callee names `setattr`, `patch` or `monkeypatch` with a string
   constant whose last dotted segment is the method
   (`patch.object(c, "add")` over several lines, `mocker.patch("pkg.C.add")`),
   or a `@patch(...)` decorator naming it, withholds. So does a write to the
   instance dict under the method's name or a key that is not a string
   constant (`c.__dict__["add"] = f`, `vars(c)["add"] = f`), a patch call that
   names the method as a keyword (`patch.multiple(c, add=f)`), and a
   `setattr`-style call whose name argument is not a string constant
   (`setattr(c, name, f)`) (#19495 item 3). An instance-dict call that may
   write the method withholds too: `.update(...)` with a keyword naming it,
   a `**` keyword, a non-literal positional argument or a dict literal key
   that is the name or not a string constant (`c.__dict__.update(add=f)`),
   and `.setdefault(...)` whose first argument is the name or not a string
   constant (#19495). A replacement made inside a
   helper the test calls is read the same way: each module-level function
   the test calls by bare name and each method of the test's own class it
   calls through `self.`, followed through those helpers' own such calls (at
   most 16), is parsed like the test body, and every definition of a twice
   defined name counts. The method-result credit
   (`strong_oracle_observes_owner_method_result`) uses the same reading
   (#19495). A helper imported from another module that the test body calls is
   not followed. A `patch(...)` or `mock.patch(...)` whose target, or a
   `patch.object(...)` whose name, is not spelled out may write the method;
   `client.patch(url)` is no such call. A write under `__class__`, `__code__` or `__getattribute__`
   counts as a write of every method.
   Code of the test's own file outside its tests is read by the same rules, for
   both credits, for the operator and built-in calls that run a dunder
   method, and for an assertion that repeats a word of the changed line, which
   a stand-in can return too (#22176). Whether a given hook, helper or context manager runs before
   the test is not decided: a write anywhere outside the tests (module level,
   class bodies, hooks, helpers, autouse fixtures) counts for every test of the
   file. Three things do not count: a write in a method on its own first
   parameter (`self.record = 3`, `self.__dict__.update(kw)`), unless the method
   binds that name again; a fixture that runs on request or a module-level
   helper (`teardown_module` and `teardown_function` included), when neither
   the test nor code outside the tests spells its name; and a function that is
   named like a test (`test...`) and is no fixture. A function of another test
   file is not read; handing it the owner's class withholds: bare, under an alias, in a literal container,
   through a parameter of a helper in the file or, in a call that is a whole
   statement, `with` item or decorator, named in a string
   (`install(Stats, record=fake)`, `with swapped(Stats):`). A call whose name
   starts with `assert` does not count, nor one inside an expression whose name
   starts with a capital (`CLIENT = Client(Stats)`). A module counts as another
   test file when it is imported relative to the test or a word of its dotted
   path, the imported name included, starts like test support (`test`,
   `helper`, `fixture`, `support`, `stub`, `fake`, `mock`, `double`, or a
   top-level `util...`) and it is not a known library (`unittest`, `pytest`,
   `django`, ...); so does a function a fixture or helper receives as a
   parameter. When a helper of the file hands its own parameter on like this,
   every call that may run a function of the file counts as doing so (a bare
   name it does not import, or a method it defines or an attribute it sets
   with a plain assignment). Not read: a helper of the file that another function runs
   (`pool.submit(helper, Stats)`, `self.addCleanup(helper, Stats)`), a parameter
   default of a fixture or helper that nothing names
   (`def _x(v=install(Stats))`) or a decorator argument of such a fixture, a method
   the test class inherits from another file (`self.swap(Stats)`), what a file
   replaces for a test it inherits from a class of another file, a fixture
   or helper of the file that only another file names (a `conftest.py` fixture
   that asks for the fixture this file overrides, `usefixtures` in
   `pytest.ini`), a helper called under a computed name (`globals()[name]()`),
   what a helper called by the test body itself hands to another file, a
   function of another file that is not handed the class (`install("src.stats", record=fake)` names only the
   module), a test support module without such a name, an object of another
   file kept in a variable (`kit = Kit(); kit.install(Stats)`), a class that
   reaches the call through a helper object or an expression
   (`install(type(Stats(1)))`), a fixture of a `conftest.py` that replaces the method through a local alias, and what
   another test's body or decorators leave behind. The credit for a field the
   changed line stores (`stats.record(3); assert stats.total == 4`) uses this
   reading too, with one difference: a write under a computed name counts only
   when its object may be the class or is not a dotted name, since factories
   fill the same fields (`setattr(user, key, value)`) (#22236).
   A module function, or a whole class, is replaced on its module, and
   `price` is an attribute of many objects, so for it a write outside the tests
   counts only when the object may be the owner's module or one that exports it
   again (#22236): a name bound to the module (`target = prices`, `for each in
   [prices]:`, `self.prices = prices`), or a parameter of a function of the file
   when a call hands the module to a function of the file (`def swap(module):
   module.price = fake`, `swap(prices)`; a computed name counts as every name). Only
   what the called function, and the functions, methods and constructors it names,
   write counts, on whichever argument, or what any function of the file writes when
   the call cannot be followed to one. Handing the module to a function of another
   test file (`install(prices)`) withholds for everything in it, and so does
   handing it to any function of the file once one of them hands its own parameter
   on to such a function; a string
   (`load("prices.json")`) does not. A write on the imported name itself
   (`prices.price = fake`) or its dotted path in a string, or in a name bound to one
   (`patch("src.prices.price")`, `patch(TARGET)`), counts in a helper, one named
   `setup_prices` too, and in a class body; at module level, in a setup hook of
   pytest or unittest and in a fixture it is left to the fixture rules, which know
   the tests it runs for, unless the file imports the module under a second name
   (`import src.prices as other`). Writes in a teardown hook, and in a helper only
   such a hook calls, do not count. Credit is withheld also when the test calls a
   name it imported from the module before the write. Not read: a module reached as
   `importlib.import_module(...)`, through a call or a subscript (`current().price =
   fake`), a fixture's value, or an object built from it
   (`Swapper(prices).start()`); a write of `vars(prices)` at module level or in a
   hook, or through `monkeypatch.setitem`; `functools.partial(swap, prices)()`; a string handed to another function
   (`install("src.prices")`); a path put together from parts
   (`patch(f"{MODULE}.price")`); a teardown hook that a setup hook calls; a method
   inherited from a class of another file (`self.swap(prices)`); a module one helper
   keeps on an object or in a `global` name and another writes on;
   `prices.__setattr__("price", fake)` at module level or in a hook; a class under a
   computed name when it comes from a call or `Stats.__mro__`; `f = prices.price;
   f.__code__ = ...`; a helper that is named like an assertion; a helper the test
   body itself hands the module to; and a module name bound to a stand-in (`prices =
   Fake()`). Other fixture replacements are decided
   by the fixture rules. A test body that cannot
   be parsed withholds; an owner that cannot be parsed withholds when the
   changed line's own text is a field store (credit removed only). A store
   line with several targets keeps its credit when any of their fields
   reaches the result.
10. **Changed elements match whole literals.** For a dict or list literal
    change, a changed value is observed only when it appears in the
    assertion as a whole literal token: a number not adjacent to a digit,
    letter, `_` or `.`; a string as a complete quoted literal with the
    same content. A changed key is observed by a literal subscript or
    `.get(` of that key, and a changed list index by a literal subscript
    of that index (unchanged). A method-result local reads a changed list
    index the same way only when the method returns the list as the changed
    line writes it: `return [...]`, or `name = [...]` followed at the same
    depth by a plain `return name`, with nothing between them that names
    the list except a store into another literal index (#18735). A call on
    the list, a slice, a wrapping, a rebinding, a comprehension or a branch
    keeps the reading of the whole result. A changed value literal counts only when
    the same assertion does not subscript, by literal or `.get(`, a key
    or index of that collection other than a changed one; an equal value
    held by an unchanged sibling is not the changed element. A
    whole-collection comparison counts only when a dict or list display is
    the other compared operand of the assertion, not when `== {` or `== [`
    appears anywhere in its text. Equality is symmetric: the display may be
    written first (`assert {...} == whole_config()`), and then it must be
    the whole left operand (#18369). The other operand must hold on every
    path (an `or` or conditional tail, even after an `and`, refuses), and an
    order-erasing wrapper such as `set(...)`, `sorted(...)` or `Counter(...)`
    around it refuses.
    A changed element on its own line of a multi-line literal bound by
    `return` or an assignment is judged as the joined enclosing literal, so
    the same rules apply as for a one-line literal.
    A literal slice or negative index is resolved to the elements it reads
    (#20312). When the assertion is one equality (`assert L == R`, or a
    two-operand `assertEqual`, `assertListEqual` or `assertSequenceEqual`),
    one operand is a dotted name or call followed only by a chain of
    subscripts, each a decimal integer or a slice of decimal integers with
    at least one slice or negative index among them, and the other operand
    is a literal, the chain is applied to the positions of the changed
    literal as Python applies it. The assertion observes the change exactly
    when a changed position is among those selected:
    `triple(1, 2, 3)[:1] == [1]` does not observe a change to the second
    element and `triple(1, 2, 3)[-2] == 4` does. A literal with an unpacked
    or generated element, an index out of range, a zero step, a computed
    bound, a subscript below a single element and any other assertion shape
    keep the reading above.
    A returned tuple is read the same way (#20312): when a one-line
    `return a, b` or `return (a, b)` changes some elements and keeps their
    number, an equality of the owner's result with a literal does not
    observe the change when its subscripts read only unchanged elements
    (`span(3, 7)[0] == 3`, also with a plain positive index), and neither
    does `len(span(3, 7)) == 2`. The rule only withholds credit. A starred
    element, a generator, a decorated owner other than a static or class
    method, a shadowed `len` and any other assertion keep their reading.
11. **The f-string length gate reads the crediting assertion.** For a
    changed f-string whose literal text changed and whose interpolations
    did not, an assertion that is a pure `len(...)` aggregate cannot
    credit any branch. Another assertion credits only when it satisfies
    the branch itself, under rule 4. Today the gate passes when any
    strong assertion is not a pure `len` aggregate, even one that does not
    observe the owner.

### Admissions from mutation evidence

These three rules were added on 2026-10-04 after #6603 showed that each
shape fails on a non-equivalent mutant of its owner (corpus cases
`py-spec0233-ex08-almost-equal`, `py-spec0233-ex20-raises-regex` and
`py-spec0233-ex21-exc-value` in #6597). The runtime outcome calibrates
the rule; ripr still reports only what the static shape shows.

12. **`assertAlmostEqual` pins a value.** A call statement
    `self.assertAlmostEqual(...)` assigns `exact_value` / strong, as
    `pytest.approx` does (Decision 6). At its default seven places it
    fails for any change of at least `1e-7` in the observed value. That
    holds only for the default tolerance: with an explicit `places=` or
    `delta=` (by keyword, or positionally as the third argument for
    `places` or the fifth for `delta`; the fourth is `msg`), or with a
    `*` or `**` spread that may carry either, the call is
    `relational_check` / weak, because static evidence cannot tell whether the band excludes
    the pre-change value. The corpus evidence covers the default form
    only. A change smaller than the tolerance is not discriminated, and
    ripr does not compute the size of a change; that is the same limit
    Decision 6 accepts for `pytest.approx`, whose default relative
    tolerance of `1e-6` is coarser. A literal `None` in either position
    counts as absent, since `unittest` then uses the default. The
    call must use a bound instance method of a directly imported stock
    `unittest.TestCase`. An undecorated test's instance argument can be
    called `self` or `cls`; zero-argument `super()` on that instance also
    binds the method. A classmethod receives the class and leaves the
    inherited assertion unbound. An undefined receiver, an arbitrary helper,
    a replaced method, or a class or function whose binding cannot be
    established receives no rule-12 credit (#7567). The class may define
    setup and teardown hooks, helper methods and plain class attributes,
    which leave the bound assertion unchanged. Credit is withheld when the
    class is not a top-level class whose single base is that stock
    `TestCase`, when another local class subclasses it, when the test
    method carries a decorator other than `unittest.skip`, `skipIf` or
    `skipUnless` (whether such a test runs is read separately), for a test
    inherited from a mixin, and when any
    class statement defines or assigns `assertAlmostEqual`, `fail`,
    `failureException`, `run`, `debug`, `__call__`, `__class__`,
    `__getattr__`, `__getattribute__`, `__init_subclass__`, `__new__` or
    `_callTestMethod`, writes through `setattr` or `__dict__`, or is a
    statement other than a method, a plain name assignment, a constant
    expression or `pass`. These limits withhold credit; they never award
    it. `assertNotAlmostEqual` stays unrecorded.
13. **The callable of an exception assertion is called.** In a call
    statement whose last segment is `assertRaises` or `assertRaisesRegex`,
    or `raises` read as `pytest.raises`, the positional argument right
    after the exception class (after the expected regex for
    `assertRaisesRegex`) is the function the assertion calls when it is a
    bare or dotted name. The test relates to that owner as R1
    `syntactic_call`, under the same identity checks as a written call
    (rule 7 applies), and the assertion keeps its table row, with one
    exception: in the callable form, pytest passes keyword arguments,
    `match=` included, to the callable rather than checking the message,
    so `pytest.raises(E, f, ..., match=...)` is `broad_error` / weak, whatever
    the callable is. A lambda or any other expression in that position is
    not read as a relation. The call the callable form makes, with the
    positional and keyword arguments both frameworks pass on, binds its
    literal arguments for the boundary rule and rule 20 like a written
    call: `assertRaisesRegex(KeyError, 'big', check, 20)` places `n` at 20.
14. **A bound exception compared by value pins the error.** A `with` item
    `pytest.raises(...) as N` (or bare `raises`), or
    `self.assertRaises(...) as N` or `self.assertRaisesRegex(...) as N`
    (no other receiver), is recorded `exact_error_variant` / strong when a statement after the
    `with` statement, in the same test body, asserts `==` (an `assert`
    with one `==`, an `==` conjunct of an `assert` whose test is a positive
    `and` chain (#15646; a chain in which any operand could rebind or
    mutate `N` promotes nothing), or `assertEqual`) between two operands, one of which
    is a value-preserving read of the exception: `N.value` (pytest) or
    `N.exception` (unittest), alone, as `str(...)` or `repr(...)` of it,
    or as its `.args` or a literal index of `.args`, and whose other operand
    does not name `N` (`str(N.value) == repr(N.value)` holds for any
    message). A coarser read such
    as `len(str(N.value))` or `type(N.value)` does not promote. The same
    promotion, under the same no-rebind rules, applies to a membership check
    whose needle is such a value-preserving read and whose container is a
    non-empty tuple, list or set of string literals only, when a
    message-only raise edit is readable and the old message is one member
    while the new message is not (`assert str(N.value) in ("old", "other")`
    or `self.assertIn(str(N.exception), ("old", "other"))`, #17436). When
    both messages appear among those literals, when neither does, when the
    container has any non-literal element, or when the needle is not the
    bound exception, membership does not promote. A container with a member
    besides the old message promotes only when a pass must have seen the
    changed raise: the `with` body is one direct call of the changed owner
    whose arguments cannot raise (literals, names, and `io.StringIO` or
    `io.BytesIO` over a literal), no test-side code may translate the error,
    and no other `raise` or `assert` in the owner's module can give one of
    the members. One whose message is not a plain literal, or whose
    class is not a builtin exception, counts as one that can. For `KeyError`,
    which shows its argument's `repr`, a message with a quote, a backslash or
    a non-printable character does not promote. The owner
    must also run nothing else that can raise. Its body is followed from the
    first statement, taking one arm of an `if` when the call's literal
    arguments decide it, and any other call, subscript, attribute read,
    arithmetic, unpacking, loop, `with` or decorator refuses. The body of the
    `try` whose handler holds the changed raise is exempt when that handler
    takes every class the test expects; otherwise, when the test expects no
    class an `AttributeError` is, it may call a method without arguments on
    `None`, or a plain read, text or (where a `UnicodeError` would not pass
    either) codec method on another value built from
    literals. A name also refuses unless every path so far binds it, one
    top-level statement of the module binds it, or it is a builtin; so do a
    call that does not fit the signature, an `isinstance` whose class name
    the module or the owner binds, and an owner its module binds twice. A
    single-member container needs none of this and follows `==`. No
    statement in between may assign `N`, or an attribute or subscript
    reached through it (`N.value.args = ('blank',)`), alone or in a tuple,
    list or starred target or by a walrus, or call a method on `N` or on
    such an attribute, or pass either to a call other than `str`, `repr`, `len`, `type` or
    `isinstance` (`setattr(N.value, ...)`), or assign a value that reads
    `N`; a compound statement in between also ends the search. One such
    assignment is read (#20586): `name = <read>`, with a plain local name and
    one of the reads above. The comparison may then use `name` for the read,
    or, when `name` holds the error itself, `str(name)`, `repr(name)`,
    `name.args` or a literal index of it. The bounds on `N` apply to `name`
    too, the other operand is a literal, and only such assignments and
    assertions that call nothing but pure builtins stand between the `with`
    and the comparison. It counts only when the literal is what the changed
    `raise` gives in that part of the error on exactly one side of the edit:
    `err.args[0] == 404` says nothing about a changed second argument, and the
    text of another raise says nothing about this one (#21947). The other
    operand must not follow the error (#20586): a call of a plain function,
    which may call the owner again, another caught error (`str(other.value)`,
    with `other` bound in a `raises` header), or a name assigned from one of
    these after the `with` promotes nothing. A class, a method such as
    `.format(...)`, a pure builtin, a name imported from the standard library
    on one line (`dedent`) and a helper of the test file that calls only these
    may build it. A helper imported from another file is not read. `return`, `pytest.skip`,
    `pytest.xfail`, `pytest.exit`, `self.skipTest` and a rebound `str` or
    `repr` end the search. A name assigned before the `with` is not followed. The joined comparison text omits its failure message. A comparison inside the `with` body
    does not count: it runs only when nothing is raised. Rule 1 applies
    to that comparison first: a tautology does not promote. The value
    assertion keeps its own table row. The promoted item, its `with`
    body and that comparison form one assertion for rules 4 and 6: its
    text is the three together, so a direct owner call in the body meets
    the owner-name credit branch even when the change is only the
    exception message and the comparison holds the old message.

### Admissions from the Python verdict corpus

These five rules were added on 2026-10-05 from the Python verdict corpus
(#6597): #6599 (false actionable), #6600 (false `exposed`) and #6601
(Hypothesis inputs read as fixtures). As with rules 12 to 14, a corpus
mutant calibrates the rule; ripr reports only the static shape.

15. **An `and` chain asserts each conjunct.** `assert A and B` fails when
    either conjunct is false, so it is read as the strongest of its
    conjuncts under the table, rule 1 applying to each. The assertion
    text the rule 4 gates read holds only the conjuncts of that strongest
    strength, so an exact conjunct on something else does not credit a
    weak conjunct on the owner (`fee(10) > 0 and other == 5` does not
    observe `fee`). `or`,
    `not` and any other boolean form stay `smoke_only` / smoke, with one
    exception (#9542, RIPR-SPEC-0028): a bare `assert f(lit, ..)` or
    `assert not f(lit, ..)` whose single resolved workspace function owner
    provably returns `bool` is an exact pin, read as `f(lit, ..) == True` /
    `== False`. A plain-name argument counts as such a literal only when it
    is a direct, settled pytest parametrize argname of the test with
    recorded cases, rebound nowhere in the test body (no statement binding
    and no `:=`) and not a Hypothesis input (#15310); every other name keeps
    the assertion smoke. The same credit applies to `assert recv.m(lit, ..)`
    when `recv` provably is an instance of the one workspace class that owns
    the undecorated method `m`: an inline `Cls(..)`, or a local bound exactly
    once, at the test's top level before the assertion, to `Cls(..)` and
    used nowhere else in the test function but as the receiver of such
    assertions on the same method (no alias, container, argument, attribute
    read or write, or call of another method on it, asserted or not). Every constructor argument must be a
    literal; no fixture, parameter, attribute or factory receiver qualifies.
    The class is imported from its owner module and has no keyword, base other
    than `object`, `__new__` or `__getattribute__`, and the owner module does
    not replace the method (`X.m = ..`, `del X.m`, `setattr(`) (#18687). A
    class `__init__` must only store a parameter or a literal in
    `self.<name>`: a call, control flow or `super()` there refuses. Any
    attribute write named like the method or a dunder (`X.__new__ = ..`,
    `X.__init__ = ..`), any attribute write whose target path starts at the
    class or an alias of it (`X.at = ..`, `X.a.b = ..`; an alias is a plain
    or annotated `A = X` or an import `as A` of it), an attribute write
    named like the class (`impl.X = Replacement` rebinds the module's
    export), and the text
    `__class__`, `setattr(`, `__setattr__` or `__dict__` refuse when found
    anywhere in the owner module, the whole test file or an
    `__init__.py` in any directory above the owner file (a namespace
    subpackage without one does not end the walk). A
    known-bool builtin is a `bool` operand unless the owner module binds its
    name or contains any `:=`, and so is a string-predicate call
    on a `str` or `bytes` literal. A string predicate on a name or attribute
    is not read: a parameter holds whatever the assertion passes, so
    `suffix.startswith("/")` asserted with `123` raises. For the same reason
    `startswith` / `endswith` take one literal of the receiver's kind or a
    tuple of them, and the other predicates take no argument. Residual, not
    established: a custom `__eq__` returning a non-bool, a lying `-> bool`
    annotation, rewrites from a module other than those three, and
    writes through an expression that only evaluates to the class
    (`[X][0].at = ..`, `type(x).at = ..`).
    Native Python repo analysis uses this same bare-call
    rule when the selected inventory is complete and the source identifies
    the callee. A capped or incomplete inventory cannot establish uniqueness
    for this credit (#10945).
16. **A constant offset is a static boundary operand.** In a changed
    comparison, an operand `C - k` or `C + k`, where `k` is an integer
    literal and `C` a literal or a module constant resolving to one, is
    the boundary value `C - k` or `C + k` for boundary activation, as a
    plain constant is today. The same shift applies to a name bound by a
    literal `parametrize` or `@example` row (`threshold - 1`). A `return` of a comparison still reads as a
    return value unless both operands are plain names or literals, so
    `return total + 1 > limit` keeps its return-value probe.
    A call the test writes only in code that never runs places no input
    for the boundary rule: the body of an `if` or `while` whose condition
    is a falsy literal (`if False:`, `if 0:`), the `else` of an `if` whose
    condition is a truthy literal, and the rest of a block after an
    unconditional `return`, `raise`, `break`, `continue` or test-framework
    skip or fail. Any other condition is not evaluated, so a branch that
    may run keeps its call (#19737, `python_dead_branch_boundary_row`).
    When one end of a range check moves between its inclusive and exclusive
    form (`0 <= n < 10` -> `0 <= n <= 10`, or the same comparisons joined by
    `and`, under any number of `not`), a call is on the boundary when that
    comparison's operands are equal and every other comparison holds: the two
    versions then answer differently. Operands are bare names and numbers, and
    the two equal values must be numbers, bools or strings: `None < None` raises
    on both versions. A trailing comment is not part of the condition,
    and the changed line must hold the whole condition, up to a `not` above it.
    A parameter rebound only by `n = int(n)` or `n = float(n)` keeps the
    integer a call passes, up to 2^53, unless the file binds that `int` or
    `float` itself or star-imports a module that has no standard library name. A float end is read below 2^53. This reading only adds credit to a changed `if`
    or `while` condition or to the test of an `a if test else b`
    that is a whole returned or assigned value. Whether the result of the branch
    survives to the assertion (`return min(x, 3)`) is not read, as for a lone
    comparison (#22189), nor whether an earlier guard sends the call away (#22370). With no such call the line keeps the answer it had,
    and so does an `elif`, which an earlier branch may have decided, and any
    other edit of the condition (`or`, a moved number, two changed
    operators) (#21999).
17. **An assertion on the written channel observes a changed effect.**
    When the changed line is a statement whose effect is a write rather
    than a value, a strong assertion in a related test that calls the
    owner credits `direct` with reason
    `strong_oracle_observes_changed_effect_channel` when it compares, with
    `==`, the channel that line writes. The test must call the owner by a
    module-identified name (a free function), a method owner on a
    local bound to its class, or a `@classmethod` or `@staticmethod` owner
    on that local or on its imported class, by its name or an import alias
    the test does not rebind (rule 9, #7634). A method's or classmethod's
    first parameter is its receiver whatever it is named; a staticmethod
    has none. The channels:
    - `print(...)` or `sys.stdout.write(...)`: `capsys`, `capfd` or their
      binary forms' `readouterr().out`, inline or through a local the
      test binds once to `readouterr()` after an owner call;
      `print(..., file=sys.stderr)` or `sys.stderr.write(...)`: the same
      with `.err`. The capture must be a test parameter. A capture taken
      before the owner runs holds none of its output.
    - `p.write_text(...)` or `p.write_bytes(...)` on an owner parameter
      `p`: `L.read_text()` or `L.read_bytes()` of the local `L` the test
      passes as `p`, by position or keyword. A local passed for another
      parameter is another file.
    - `p.m(...)` on another owner parameter: `L.m.assert_called_once_with(`
      for the local `L` passed as `p`, with at least one argument and
      every argument pinned. That mock assertion is read as strong for
      this credit only. An argument-free `assert_called_once()`, an `ANY`
      matcher or a starred argument accepts whatever the changed call
      passes, and `assert_called_with` (last call only) or
      `assert_any_call` can be met by another call the owner makes on
      the same method, so none of them credits. A changed `p(...)` that
      calls the parameter itself is read the same way, through
      `L.assert_called_once_with(`. When the owner's only `return` is its
      last statement, `return p`, the owner is synchronous, not a
      generator, and has no decorator but `@classmethod` or
      `@staticmethod` (#7634), which only bind the call, `p` is never rebound, and the body has no
      `lambda`, `for` or `:=` that could rebind it, a local the test binds
      once to the owner's result is the mock it passed as well, for both
      `p(...)` and `p.m(...)` (#7586). Any other decorator, or one whose
      name cannot be read, leaves the result uncredited.
      Either form credits only when the pinned expectation reads the new
      arguments as a different call. A changed argument count or keyword
      set does. So does a rewritten argument when neither side keeps the
      other inside it (`'hi'` to `'welcome'`, two literals of different
      value; `'hi'` to `"hi"` is the same value), or when one side is the
      other, a single operand, under literal arithmetic that is not an
      identity (`n + 1`, `n * 100`, but not `n + 0`, `n * 1` or `n + ''`). Any other rewrite that keeps the old
      argument inside it (`abs(n)`, `max(n, 0)`, `n or 0`, `(n)`, `n.real`,
      or `int(n)` to `n`) can return it unchanged at the input the test
      passes (`abs(1) == 1`), so the pinned expectation may still hold and
      the change does not credit. A starred argument on either side
      cannot be aligned and does not credit. An old line that is not one call
      statement (it carries a comment or assigns the result) cannot be
      compared and does not credit; a call to another callee, or a line
      with no old counterpart, does.
    - `self.a = ...` or an augmented assignment in a method owner:
      `L.a`, where `L` is a local bound to the owner's class whose
      method the test calls (rule 9's bound receiver).
    On every channel the assertion must start on or after the line of
    the test's first owner call: a read above it sees the state before
    the changed effect could run, on both sides of the change. An
    assertion with no known source line does not credit here.
    Rule 6 still applies on the error path.
    A comparison supplied by bounded assertion-helper resolution does not
    establish that an `async def` or generator owner's body ran. Such an
    owner receives no helper-derived credit, including through a method-name
    branch when the changed effect has no modeled channel. Generator refusal
    conservatively reads a whole `yield` identifier in the owner's source,
    including f-string expressions, strings and nested scopes; it does not
    claim precise generator execution. Raw assertions and mock expectations
    keep their existing rules. Synchronous function-result helpers retain
    the ordinary substituted-assertion reading.
    For helpers whose definition reads a parameter field, credit additionally
    requires a direct field compared with a literal expected operand, retained
    helper/class/module/receiver bindings, and an eager straight-line test body.
    Defining-module attribute writes join caller rebinding facts, including the
    original imported constructor name when the caller uses an import alias.
    Copies or aliases used as expected values, replaced helpers or methods,
    overwritten fields, deferred calls, definition-time calls and multiline
    call-shaped literal text do not establish field-helper credit. Supported
    field helpers use only changed-effect observation; a method-name token
    cannot restore credit. The observed receiver's own call must precede its
    helper call, including when several receivers or same-line statements exist.
    A refused helper's origin survives the reported-oracle fallback; an unrelated
    raw assertion retains its own origin. This bounded rule does not change the
    existing generic parameter/result-helper interpretation or claim general
    Python alias analysis or arbitrary helper execution.
18. **A self-computed expected value does not credit.** Following
    RIPR-SPEC-0035, an assertion does not credit when every compared
    operand that names the owner is computed with a top-level
    arithmetic operator and another operand is a call to something else:
    `assert checkout(1000) == 1000 + tax(1000)` for a changed `tax`. A
    change to `tax` moves both sides together. `assert tax(1000) + 1 ==
    81` still credits, because its other side is a literal.
19. **Hypothesis inputs are generated, not fixtures.** The parameters a
    `@given(...)` decorator supplies (positional strategies fill the
    rightmost positional parameters, keyword strategies the named ones;
    an unpairable `@given` supplies them all) are not pytest fixtures, so
    they never produce `unresolved_pytest_fixture`. `@example(...)` rows
    bind parameters like literal `parametrize` cases (positional values
    fill the rightmost parameters, as many as there are values; keyword
    values the named ones); a chained
    `@example(...).xfail()` or `.via(...)` row is skipped. An `@example`
    row also binds only while the test's effective settings still run
    `Phase.explicit`: a static `@settings(phases=...)` (imported or
    aliased `settings`) that omits it, or one whose phases cannot be read
    (an unresolved name, a `**` expansion), withholds every row (#10752). A `@given`
    test gives `static_unknown`, `property_based_test`, only when it has
    assertions and either none is strong, or it has no `@example` row and
    its body reads a generated parameter. A `parametrize` mark binds
    other parameters, so it does not stand in for an `@example` row. A `@given` test with no
    assertion reads reach-only like any other test, because it has no
    oracle for the generated inputs to hide.
20. **A changed term that every asserted input makes zero is not
    activated.** When the whole difference between the old and the new
    line is one additive call term, `+ f(args)` or `- f(args)`, removed or
    added, the term changes the owner's result only for inputs where it
    is nonzero. The term must sit after an operand and before a closing
    bracket, a comma, another additive operator, a comment or the end of
    the line, so that dropping it leaves the rest of the expression as it
    was (`x - f(y) * 2` is not such a term). `f` must be a module function
    of the owner's file whose body, after an optional docstring, is
    exactly `if P OP V: return A` then `return B`, where `P` is a
    parameter, `OP` one comparison, and `V`, `A` and `B` are literals or
    module constants RIPR-SPEC-0028's boundary rule resolves. `f` must be
    the file's only definition of that name, undecorated and not `async`;
    the owner must not bind the name or take it as a parameter; and no
    related test may patch, `setattr` or assign an attribute of that name.
    On the changed line the term may not sit in a string, a comment or a
    `def` header, and the rule does not run on a line of a multi-line
    `def` header (docstring lines produce no finding at all); at the end
    of a line the line's brackets must balance with no `\` continuation. The term's argument for `P` must resolve in each strong
    owner call the boundary rule reads: a literal, such a constant, or an
    owner parameter that call binds to a literal and that the owner body
    never rebinds (a body with a `for`, a comprehension, a lambda, a
    walrus, a nested scope or `async` code has no such parameter). Every
    strong related test must contribute such a call: a strong test whose
    owner call binds nothing (`*args`, a comment inside the arguments) or
    that has no recognized owner call leaves the rule unresolved. When
    every call resolves and every one evaluates the term to integer `0`,
    the finding is `weakly_exposed` and names `f(args) != 0` as the
    missing discriminator, with the observed argument values. Any
    unresolved call, any nonzero value (a float `0.0` changes an integer's
    type, so it is nonzero here), or no analyzable call leaves the verdict
    to the other rules. The rule reads one call deep and does not run for
    a method owner. Known limits, each of which can withhold credit from a
    term a test does activate: a callee rebound by a module-level
    assignment or import rather than a `def`, a callee patched by a
    fixture, `setUp` or class decorator rather than in the related test
    itself, a string spanning several lines, brackets opened on an
    earlier line, and an owner call made through a test helper.

21. **An explicit `approx` band is evaluated where it is decidable, else
    abstains on a numeric edit.** Rule 12 reads `pytest.approx(expected)`
    at its default tolerance as pinning the value. When the assertion the
    row selects passes an explicit band, `approx(expected, rel=...)`,
    `abs=...`, a positional second or third argument, or a `*` or `**`
    spread that may carry one (a literal `None` counts as absent), the
    band may admit the pre-change value. These shapes are evaluated. The
    owner's result is `+ - * /` arithmetic over numeric literals and its
    own parameters, read from: an undecorated one-statement function whose
    changed line is `return <expr>`; the same function decorated only by
    `functools.lru_cache` (bare, or called with a literal `maxsize` and
    `typed` and nothing else) or `functools.cache`, the name resolving to
    `functools` and bound once in the module, with no attribute write in
    the owner's or the test's module naming the decorator
    (`functools.lru_cache = ...` replaces it under a bound `functools`),
    which returns the function's own result (#13723); a function whose body
    is single-line `name = <expr>` assignments then `return <expr>`, when
    the file's whole diff is the changed line and exactly one body statement spells it, so the old
    body is the new body with the old line put back (#13723); or a
    one-statement method of a module-level class bound once, with no
    decorator, base or class keyword, whose body holds only undecorated
    non-dunder `def`s, a docstring or `pass`, whose method name no
    attribute write in the module names and with no dunder attribute write
    in the module (`Rates.__getattribute__ = ...` redirects the lookup),
    called as `Class().<method>(...)`
    with no constructor arguments, `Class` imported under its own name from
    the owner's module and never rebound or attribute-written, nor any
    dunder attribute written, by the test module (#13723). The assertion is `<call>(<numeric literals>) ==
    approx(<expected>, <rel>, <abs>, <nan_ok>)` in either operand order,
    the band by keyword or positionally in pytest's parameter order (a
    positional `nan_ok` must be `True` or `False`, and a parameter passed
    twice is not read). The `approx` must be pytest's own: `pytest.approx`
    through a plain `import pytest`, or `approx` through `from pytest import
    approx`, bound once in the test's module, not shadowed by the test and
    not attribute-patched; a project helper also named `approx` may read
    its arguments differently (an absolute tolerance), so its band is not
    read (#13723). The expected value and each band are numeric
    literals or constants of the test's own module that the test-module
    constant reading of RIPR-SPEC-0028 (#10707) holds at their value
    (#13723). The old and new results are compared with pytest's tolerance (`abs` alone, else the larger of
    `rel * |expected|` and `abs`, default `1e-12`). An old result inside
    the band and a new result outside it is `exposed`
    (`py-idioms-approx-constant-outside-tolerance`,
    `py-bands-positional-band-outside`); both inside, for
    every selected strong assertion and with no unbanded strong
    assertion, is `weakly_exposed` naming the band, whatever the changed
    line's probe family
    (`py-idioms-approx-constant-within-tolerance`, whose old reading as
    `exposed` was a false exposed, and `py-bands-positional-band-within`,
    `py-bands-non-literal-band`, `py-bands-decorated-owner`,
    `py-bands-longer-body`, `py-bands-method-owner`). Everything else stays
    `static_unknown` with the static limit `unsupported_syntax` naming the
    band: an old result already outside the band, a result within `1e-9`
    (relative) of the band edge, a non-literal argument, a `*` or `**`
    spread, a constant the test or its module may rebind, any other
    decorator, a body with any other statement or more than one changed
    line, a method on a class with an initializer, dunder, base or
    decorator, a receiver built with arguments or held in a name, and a
    run without the old line (repo mode). `py-bands-spread-band` pins the
    `**` spread abstention: a dict constant is mutable and its keys are
    not read.
    A bare `approx(<expected>)` (one non-spread argument, positional or
    passed as `expected=`) is read the same
    way with pytest's default band, `rel=1e-6` and `abs=1e-12` (#17641):
    an edit it absorbs is `weakly_exposed` and an edit it rejects is
    `exposed`. Where the edit is outside the read shape, the bare form
    abstains (`unsupported_syntax`) only when the changed line nudges a
    numeric literal by a margin that band could absorb: a literal whose
    relative or absolute change is at most `1e-3`, or an added or removed
    literal of magnitude at most `1e-3` (`+ 1e-9`, `+ 0` to `+ 1e-9`,
    `3.14159265` to `3.14159266`).
    It abstains the same way when every changed numeric literal is
    replaced one for one and moves by no more than the default band of
    the pinned expected value, `max(1e-6 * |expected|, 1e-12)`, taking
    the narrowest band when several tests pin a bare `approx` (#17881):
    `+ 1` to `+ 2` under `approx(1000001)`. This needs every such
    `approx` argument to be one plain decimal literal; a named or
    computed expected value leaves the reading as it was.
    The expected-value band does not apply when the edit replaces one
    factor or divisor of a returned pure product (#19429):
    `return int(text) * 2` to `* 3` under `approx(3000000)` moves the
    literal by 1 but scales the whole result, so the pin tells the two
    versions apart. This needs both lines to be `return <expr>` built
    from `*`, `/` and unary minus down to the changed literal, every
    other operand unchanged, exactly one literal changed, that literal
    non-zero and moving by more than `1e-3` of itself, and an expected
    value away from zero. Two changed factors can cancel
    (`x * 2 / 2` to `x * 3 / 3`), so they keep the abstention, as do a
    term beside the product (`x * 2 + 1`), a literal under a sum inside
    a factor (`(x + 1) * 3`) and a call argument.
    Any other edit keeps rule 12's exact-value reading, so example 7
    (`+ 1` to `+ 2` under `approx(2.0)`) stays `exposed`.
    `python_approx_default_band_absorbs` and
    `python_approx_expected_scale_absorbs` pin the false exposed this
    replaces; `python_approx_expected_scale_rejects` keeps the `+ 9`
    edit `exposed`, and `python_approx_expected_scale_factor_credits`
    keeps the scaled factor `exposed`.
22. **A `caplog.text` membership check on a changed log call is
    evaluated where it is decidable, else abstains.** When the changed
    line is a logging call (`<receiver>.debug`, `.info`, `.warning`,
    `.warn`, `.error`, `.critical` or `.exception` with a string literal)
    and the selected assertion is `<text> in caplog.text` sharing a word
    of three or more characters with that literal, the finding is
    `static_unknown` with `unsupported_syntax`, unless the formatted
    message can be evaluated. It can when all of these hold: the old and
    new lines are logging calls on the same receiver with a literal
    message and no keyword arguments, whose arguments are string or
    integer literals or owner parameters the test's own calls bind to
    such literals, formatted with `%s`, `%d`, `%i` and `%%` (no
    arguments: the message as written); the owner is an undecorated
    function whose lines between its `def` and the changed line are only
    plain `if <comparison>:` blocks, with nothing after the line but
    `return` or `pass`; every owner call of the test has a readable guard
    outcome; the test pins the capture level with exactly one
    `caplog.at_level(<level>)` block around its owner calls or one
    `caplog.set_level(<level>)` before them and makes no other call, no
    `caplog.clear`, no patching; the module configures no logger
    (`setLevel`, `propagate`, filters, handlers, `logging` configuration);
    and the asserted text holds a space after a character other than an
    upper-case letter, a digit or a space, so it is read from the message
    and not from the record header. A record is captured when its level is
    at least the pinned level. The asserted text in the old message and
    not in the new one (`py-idioms-caplog-message`, and a level lowered
    below the pin, `py-idioms-caplog-level`) is `exposed`; in both is a
    weak gap; a test that did not log the text before the edit, or any
    shape outside these bounds, abstains. A custom `log_format` is not
    read. The asserted literals are only those the assertion requires: a
    single membership or an `and` chain, never a literal under `or`. The
    receiver is `logging` or a module-level `name = logging.getLogger(...)`
    (a detached `logging.Logger(...)` or any other object abstains), the
    method is not `exception` (its traceback can hold the asserted text),
    and the test never rebinds `caplog`. `caplog` must be pytest's own
    fixture: the test requests it as a parameter and no `@pytest.fixture`
    in its module or a `conftest.py` up its directory chain defines a
    fixture of that name (including `@pytest.fixture(name="caplog")` and a decorator imported as an alias with
    `from pytest import fixture as fx`, unless a later import, assignment, `def` or `class`
    rebinds that name before the decorated def); otherwise the reading abstains. An assertion about
    unrelated text keeps its verdict.
    When the new line, and the old line if there is one, is a logging call
    (`.exception`, `.fatal`, `.log` and keyword arguments included) on one
    receiver whose last name segment contains `log` and whose arguments are
    built from literals and names without a call, the edit cannot change
    what the owner returns, so an exact, field, status-code or exception
    assertion that does not itself read `caplog` (`assert f(5) is False`,
    `== False`, or a bound `r = f(5)` then `assert r is False`) is not
    applicable to it and never credits it, however exact. Relational reads
    stay applicable for the caplog evaluation; an exact compare of a
    captured-log alias (`msgs == [...]`) is not read. A result pin in the same
    assertion as a `caplog` read (`f(5) is False and "x" not in caplog.text`),
    or with `caplog` only in its failure message, is `static_unknown` with
    `unsupported_syntax` rather than credited (#15250).
    The same evaluation reads the captured records' formatted messages,
    which carry no record header: `"<text>" in caplog.messages` and
    `"<text>" in [r.message for r in caplog.records]` (or
    `r.getMessage()`) compare one whole message, and
    `any(<text> in r.message for r in caplog.records)` finds the text
    inside one message (`any(r.message == <text> ...)`, in either operand
    order, compares a whole one). Indexed or whole-list forms (`caplog.records[0].message == ...`,
    `caplog.messages == [...]`) and a filtered `any(...)` abstain when
    they share a word with the changed message.
    An absence assertion reads the same way with the outcome inverted:
    `"<text>" not in caplog.text`, `... not in caplog.messages`,
    `... not in [r.message for r in caplog.records]` and
    `not any(<text> in r.message for r in caplog.records)` pass while no
    captured text matches. A text absent from the old message and present
    in the new one is `exposed`; absent from both (including a new call
    below the pinned level, which records nothing) is a weak gap; a text
    already present in the old message means the test fails before the
    edit and is not read. An absence literal under `or` is not required,
    as for a presence literal. The membership is read from the parsed assertion, not its text layout:
    extra spacing, parentheses, line breaks, implicit literal
    concatenation, an assertion message and a membership joined by `and`
    all read the same way, while a membership against any other receiver
    is not read.
    A local alias of a captured-log read (`msgs = caplog.text`,
    `.messages` or `.records`) reads as the read itself only when the name
    is bound once, to the read, at the assertion's own indentation and after
    every owner call, before the assertion, and appears nowhere else in the
    test but as a read inside that native assertion span (a wrapped assertion
    counts as one statement). A semicolon-separated mutation or use is a
    separate statement even on the same physical line. Native store contexts,
    including walrus expressions inside f-strings and comprehension targets,
    cannot borrow the alias's captured-log evidence (#10595). An
    alias that is appended to, rebound, deleted, used outside the selected assertion,
    taken before the call or inside a nested block keeps the abstention, as
    does a name spelled inside a quoted literal (single, double or triple
    quoted), which is data. A local called `text`, `messages` or `records`
    is not confused with the attribute of `caplog.text` and the like. The
    `caplog.text` and `.messages` reads are rebuilt on each access, so an alias
    taken before the call would hold earlier records. `.records` exposes the
    handler's record list but follows the same bounded eligibility policy (#10151).
23. **An assertion that cannot run or cannot fail is not read.** The
    assertion collector skips the dead arm of an `if` or `while` whose
    condition is a literal (`if False:`, `if 0:`, `if None:`, `while False:`;
    the arm that can run is still read) and the body of a `try` whose
    first matching handler catches `AssertionError` (a bare `except`,
    an unmodified builtin `Exception`, `BaseException` or `AssertionError`,
    the same names through a plain, unmodified `import builtins`, or a flat
    tuple of bounded builtin types) and does not raise, assert, call a `fail`
    helper or call a unittest `assert*` method. Handlers are read in order:
    proven unrelated builtin types are skipped; a first matching re-raise
    keeps the assertion even when a later broad handler swallows (#14885).
    A project, unknown, rebound or otherwise unbounded type before that match
    retains the assertion as an unresolved oracle, never as a swallowing or
    strong-oracle claim. Binding custody is conservative across the file:
    parameters and local/module bindings, opaque scopes, namespace writers
    and escaping `builtins` references refuse the type read. This does not
    resolve external monkey-patching or change the existing handler-body
    failure approximation. The same holds for a `with` item that is
    `contextlib.suppress(...)` or `raises`/`assertRaises` of `AssertionError`,
    `Exception` or `BaseException`: its body assertions are not read, because
    the failure is swallowed or required; an unbounded exception type keeps
    them as unresolved oracles. Under a `raises` or `suppress` of another type only the
    statements up to the first one that can raise are read, since later ones
    never run; only `pass` and binding a literal to plain names count as unable
    to raise, and when the first statement that can raise is compound
    (`if`, `for`, `while`, `try`, `with`, `match`, a definition) none of its
    nested assertions are read (#17971). A `suppress` item is recognised by its
    import binding, not its spelling: `from contextlib import suppress as quiet`
    and `import contextlib as cl` count, while a `suppress` name bound to
    anything else, or bound more than once in the file, keeps the body's
    assertions as unresolved oracles, as does a name assigned from an expression
    that mentions `suppress` or another such name (in any order, across
    bracketed lines), a class whose bases do, an attribute so assigned
    (`self.quiet = suppress`), and a prebuilt manager used bare (`with cm:`).
    A parameter named like the import also makes it unresolved. The binding
    scan is file-wide text: an import inside one function counts for the
    whole file. Other context managers (`open`, `patch`) are read
    in full. The `else` and `finally` blocks
    are still read. A swallowed or dead assertion cannot notice a change, so
    it must not credit one (`py-trap-dead-branch`,
    `py-trap-swallowed-assert`, #9691; the `py-unrun-*` cases add `if 0:`,
    `if None:` and `while False:` dead arms, tuple, bare and
    `builtins.AssertionError` handlers, and the live `else` arm, `else` and
    `finally` blocks and `fail`-calling handler that stay credited). An
    assertion after a definite exit in the same statement list (`return`,
    `raise`, `pytest.skip`/`fail`/`exit`/`xfail`, `sys.exit`, `os._exit`,
    `self.skipTest`) or in a `for` over an empty literal is dead too, and a
    test definition rebound later in the same scope (a second `def` of the
    name, `name = None`) is never collected, so it carries an activation
    control (`py-trap-exit-before-assert`, `py-trap-shadowed-test`; the
    `py-trap-conditional-exit` control stays credited). A top-level `if` of
    the test body whose arm that runs leaves the test the same way is a
    definite exit when its condition evaluates from source alone: literals,
    `not`, `and`/`or`, a test-local name bound once to a literal before the
    `if` and written nowhere else in the function, and `self.NAME` where the
    enclosing class body binds `NAME` once to a literal and every other
    spelling of `NAME` in the file is a `self.NAME` read. Assertions are then
    read only from the statements before the `if` and from its taken arm
    (`enabled = False` with `if not self.enabled: return`, #18853). Any other
    condition is not evaluated and the later assertions stay read, so a
    condition on the test's data keeps its credit. The class attribute is not
    read for a class another class of the file subclasses or a mixin member,
    where a subclass may rebind it; a write from another file is not seen
    (`python_class_flag_early_return_weak`,
    `python_class_flag_early_return_exposed`). When such an exit hides an
    assertion of the test the repair card suggests, the card's current test
    evidence, its recommended test shape and the next step name the exit
    (`path:line` and its `if` condition) and say the assertions after it
    never run, instead of asking to strengthen an assertion that already
    exists (#19498). The class is unchanged.
24. **A test the collector skips is activation-controlled.** A parametrize
    decorator over an empty literal table (`[]` or `()`) and an
    unconditional module-level `pytest.importorskip(...)`,
    `pytest.skip(..., allow_module_level=True)` or `pytestmark` that applies
    a recognized skip, skipif or xfail mark control every affected test the
    same way a `@pytest.mark.skip` decorator does (a condition is not
    evaluated, so a `skipif` on a name or comparison that is false on the
    host still abstains): the finding is `static_unknown` with
    `decorator_indirection`. A module may also skip when its optional
    dependency is unavailable (#17963). For a module-level `try` containing
    a single import statement and one `ImportError` or `ModuleNotFoundError`
    handler, a direct `pytest.skip(..., allow_module_level=True)` at the
    start of the handler leaves activation unknown. The import can succeed
    on another host. Require a stable pytest binding and the original
    exception name. A plain import of a known always-present module,
    a fallback without a skip or a nested conditional skip adds no control.
    A control that provably keeps the body from
    running under the default invocation is the exception: an unconditional
    `@pytest.mark.skip` or `@unittest.skip`, a module-level
    `pytest.skip(..., allow_module_level=True)`,
    an empty literal parametrize table, a parametrize mark pytest refuses at
    collection, and a later non-loop binding of the test name (rule 23). Such a test can
    fail on no edit, so it is no evidence either way: it does not raise the
    limit, and a finding no other test relates to is a gap (`weakly_exposed`,
    with `related_test_never_runs` evidence and a missing check that says to
    remove the control or add an active test), the way an `#[ignore]`d Rust
    test is.
    An `async def` test method, or one that contains a `yield` of its own,
    is the same when its class leads only to `unittest.TestCase` (#21844):
    `TestCase` drops the coroutine or generator it gets back, so the body
    never starts and the test passes. The check then names
    `unittest.IsolatedAsyncioTestCase`, and the `yield` to remove. Every
    class of the chain must be read and bound once, in blocks too, and must
    not replace a member that runs tests or pass `self` to other code. Only
    marks, skips and `patch` may decorate the method, and nothing else may
    mention the class or the method. The files of the chain and the
    `conftest.py` files above them must not look a method up by a computed
    name, and no file may name a step a project replaces to await its tests.
    Otherwise the test keeps its credit.
    The parameter table reader also applies this rule when each
    `pytest.param` row carries an unconditional skip (#17845). An inline
    list or tuple in `marks=` can name a module-level call to
    `pytest.mark.skip` with an optional reason (#17963). These sequences
    and a single mark also recognize an inline or locally assigned
    `pytest.mark.skipif(True, reason="disabled")` with one positional
    condition and a literal string reason. The condition must be `True`,
    a nonzero integer literal or the exact string `"True"`. Pytest treats
    strings as expressions, so a nonempty string alone does not imply a
    skip. A condition or reason may name one module literal, assigned
    once before the mark call and unshadowed in the class. The pytest
    import must resolve.
    For an assigned mark the binding must precede the decorator and remain
    unshadowed. In a mixed table only the skipped rows drop out. No condition
    expressions are evaluated and named containers gain no new reading.
    Gap cases: `py-trap-skipped-test`, `py-idioms-skipped-test`,
    `py-trap-empty-table`, `py-trap-shadowed-test`, and the `py-unrun-*`
    module-level `pytest.skip` and empty tuple table. The exception is narrowed
    wherever the test could still run: a unittest-style test counts only
    `unittest.skip`, a module-level `pytest.skip` and a later binding (the
    `python -m unittest` verify command ignores pytest marks, parametrize and
    `__test__`), and so does a test in a class with any base this file does
    not define other than `object` (it may be a `TestCase` the adapter cannot
    see, such as `IsolatedAsyncioTestCase` or a project base, or a base name
    the file binds more than once); a `__test__ = False` switch never counts
    (a class one is the abstract-suite idiom, re-enabled by a subclass in this
    file or another, and a literal `False` is recorded apart from an unresolved
    binding only as evidence); a module-site skip (`pytestmark`) never counts, because pytest also collects a test
    another module imports (even a module with no tests of its own) without
    them; and a rebinding counts only when it is not a `for` target (a loop may
    bind nothing), the earlier definition has no decorator other than a pytest
    or unittest mark (a registering decorator may keep and run it), and every
    mention of the name in the file is a statement that binds it (an alias
    such as `kept = test_x` keeps the definition collected). A finding beside any other
    controlled test keeps the limit, when that test's own relation, read as
    if it ran, lends an oracle (it calls the owner directly, through an
    import alias, a route client or another oracle-bearing relation), or
    when no active test reaches the owner. Beside an active related test, a
    controlled test linked only through a helper or a heuristic link would be
    one more uncertain link, so it raises no limit and the finding keeps the
    active tests' reading (#17646, #21212 cause 9:
    fixtures `python_skipif_sibling_without_oracle` and
    `python_skipif_direct_sibling_keeps_limit`). Conditional `skipif`/`skipIf`/`skipUnless`,
    every `xfail` (its outcome depends on `strict`, `raises` and the project's
    `xfail_strict`), `unittest.expectedFailure`, `importorskip`, an
    unresolved `__test__` binding and the project-level collection rules
    below (which a command line naming the file can bypass) stay
    unestablished. Not modelled: `-p no:skipping` in `addopts` (which turns
    skip marks off) and `empty_parameter_set_mark = xfail` (which runs the
    body with `NOTSET` arguments, a call no exact assertion pins); both are
    named limits, not claims that the tests run. Pytest before 7.2, which
    applies only the first base's `pytestmark` under multiple inheritance, is
    another named limit. A
    skip whose decorator root name the file also binds outside an import
    (`def skip(...)`, `skip = ...`, at any block depth) is not counted, nor
    is a module-level `pytest.skip` called through a root the file rebinds
    or patches through an attribute (`pytest.skip = ...`).
    The following limits apply to local mark aliases. The separate
    optional-import rule above checks the handler statement itself.
    A skip, skipif or xfail mark reached through a name controls the same
    tests as its inline spelling (#17963): a module-level name bound exactly
    once, by a plain single-target assignment, to a recognized mark
    (`requires_backend = pytest.mark.skipif(not HAS_BACKEND, reason="...")`,
    `slow = unittest.skip("slow")`) and used as `@requires_backend` on a
    top-level test, on a top-level test class or on a method of one, or
    listed in the module `pytestmark`; and a `pytestmark` bound in the body
    of a top-level class to a recognized mark or such a name, which controls
    that class's tests at the class site. Pytest also collects those class
    marks through plain-name bases defined earlier in the same module.
    Marks accumulate across multiple bases and intermediate classes, even
    when the subclass sets its own `pytestmark`. This reading requires
    stable class and mark bindings. A name the module may bind twice, a
    name bound to anything else, and a mark whose literal condition never
    triggers control nothing.
    A decorator imported directly from a single workspace module or
    `conftest.py` can also leave collection uncertain (#17963). Require a
    stable import in the test and a stable assignment to a pytest mark at
    the provider. A conflicting provider, a shadowed binding or a literal
    inactive condition adds no control. Runtime import resolution remains
    unconfirmed. This rule does not follow marks through an imported base
    or a chain of re-exports. Parameter rows and module skip statements
    have separate collection checks.
    A local decorator that returns a no-op function also controls the
    decorated test (#17963). A top-level synchronous test has just one
    bare decorator, defined earlier in the same module. Both names must
    have one stable binding. The plain decorator takes one argument,
    defines a zero-argument function whose sole statement is `pass`,
    `return` or `return None`, and returns that function. Neither definition
    may carry decorators, annotations or defaults. Pytest can run the
    replacement, so the original assertion earns no credit and the finding
    keeps `static_unknown` with `decorator_indirection`. A separate active
    test can still supply its own evidence. A single such replacement
    imported directly from a stable workspace definition also withholds
    credit from a top-level test. Methods, stacked replacement decorators,
    identity decorators and wrappers that call the test keep their prior
    readings.
    A pytest mark (skip, empty or refused parametrize) on a test that also
    carries a decorator other than a pytest mark or unittest decorator is not
    counted: that wrapper may return a fresh callable without the mark, which
    pytest collects and runs; nor is any parametrize collection error on such
    a test, since a class/method duplicate may come from the discarded mark.
    `unittest.skip` replaces the body itself, so it still counts under such a
    wrapper. Two things are decidable from the source and
    leave the test active: a condition that is itself the boolean literal
    that never triggers the mark and is the only condition, given with the
    string `reason` the runner requires for a boolean
    (`skipif(False, reason="...")`, `xfail(False, reason="...")`,
    `unittest.skipIf(False, "...")`, `unittest.skipUnless(True, "...")`).
    A missing or non-string reason, a second positional condition, a
    `condition=` that overrides the positional one and a `*` spread keep
    the control, because the runner then errors, skips or xfails. The
    second decidable case is `pytest.importorskip` of one bare module name that
    every interpreter ships (`json`, `math`, `re`, ...). The adapter does
    not evaluate whether any other module is installed, so `importorskip`
    of it, or with `minversion` or `reason`, still abstains
    (`py-trap-module-skipped`, `py-trap-empty-table`,
    `py-trap-skipif-false`, `py-trap-module-loaded`, #9691; the `py-unrun-*`
    cases add a module `pytestmark` skip, a module-level `pytest.skip`, an
    `importorskip` of a missing module, which abstains, and an empty tuple
    table, which is a gap, and `xfail(False, reason=...)` and
    `unittest.skipUnless(True, ...)`, which stay active and credited).
    A test pytest never collects is controlled the same way
    (`pytest.collection(...)`, #11527): a class or module that binds `__test__`
    to anything not provably the literal `True` (an absent binding stays
    collected and credited; an existing binding that cannot be resolved, such
    as a computed, destructured, `match`-arm or conditional one, withholds
    credit because collection is uncertain), a `conftest.py` `collect_ignore` or
    `collect_ignore_glob` entry that covers the file (the list may carry an
    annotation, #21505), a plain `pytest_ignore_collect` hook (#20476), and
    the pytest options
    `python_files`, `python_classes` (pytest-style classes),
    `python_functions` (pytest-style tests), `testpaths`, `norecursedirs`
    and `--ignore` / `--ignore-glob` in `addopts`, read from `pytest.ini`,
    `.pytest.ini`, `tox.ini`, `setup.cfg`, `pyproject.toml`
    `pytest.toml` and `.pytest.toml` on the test file's directory chain. A discovered
    conftest can also filter the session's items, including siblings. In
    an unadorned, uniquely named `pytest_collection_modifyitems`, the
    adapter recognizes a single `items[:] = [i for i in items if ...]`
    with `i.path.name != 'file.py'` or `'mark' not in i.keywords`. The
    first form withholds only matching basenames. The second withholds
    only a test that may carry the keyword: a mark on the test, its class,
    a base class or its module, a mark called on the test after its
    definition, a marked parametrize row or one whose id is the keyword, a
    marker or base class from a project module, also star-imported, that has
    the keyword or that this read cannot follow, the test's, class's, file's
    or a folder's own name, or a conftest or project plugin whose
    `add_marker` may add it or that ends inside an open bracket. A filter
    applies only to tests under the same
    pytest configuration folder, and only when `testpaths`, `norecursedirs`
    and `--ignore` let pytest load its conftest. A test folder with its own
    configuration file is therefore not covered by a filter above it, though
    pytest run from the outer folder does apply that filter. Keywords an
    installed plugin or a third-party decorator adds, marks and ids on rows
    of an imported parametrize table, and parameter ids of a conftest
    fixture are not read.
    Reordering the list or notifying `pytest_deselected` alone leaves
    credit intact. Other mutations and dynamic hook registration are
    outside this read (#15635). The read is
    parse-everything-or-refuse: a collection form the adapter cannot
    evaluate (a computed `collect_ignore`, another collection hook, a character
    class, an unparsable or unreadable file, `-o`, `-c` or `--rootdir` in
    `addopts`) withholds credit for its scope. One hook is read: a plain
    undecorated `def pytest_collect_file(...)` whose body names no other
    collection switch is inert (#20293), because pytest calls every
    implementation of that hook and keeps every collector returned, so it can
    add items for another file type and cannot stop a test module from being
    collected. A decorated one (a hook wrapper may replace the combined
    result), an assigned one or one held by a class still withholds credit. An `addopts` `-m` or `-k`
    expression is evaluated against the marks the test file states (on the
    function, its classes, their same-file base classes and `pytestmark`)
    and the names pytest matches keywords against (including attributes
    assigned onto the test function); a test it rejects is controlled by
    `pytest.collection(-m)` or `pytest.collection(-k)`. A decorator, a base
    class from another project file, a computed `pytestmark` element or a
    parametrize row that is not a plain literal is followed through the
    project's own files, and only a sign of the name found there leaves the
    answer unevaluated; a library's decorator or base class
    (`unittest.skipIf`, `IsolatedAsyncioTestCase`) counts as carrying none.
    An answer that depends on a mark a conftest adds, or on an expression
    longer than 256 tokens, is unevaluated, and so is a test inherited from
    another module (#17852), whose marks two files state. A later `pytestmark` assignment
    replaces an earlier one. A chain
    conftest's `pytest_collection_modifyitems` hook that can skip, xfail
    or remove items, or adds a mark other than a literal ordinary
    `pytest.mark.<name>` (a hoisted `OFF = pytest.mark.skip(..)`, a
    `getattr(pytest.mark, ..)`), controls the tests it singles out, or
    every test below it. It singles out tests only when every action on an
    item stands in the body of an `if` that compares `item.name`, `nodeid`,
    `originalname` or `keywords` with string literals by `==` or `in`, or
    looks a mark up by a literal name (an `or` of those, or an `and` with
    one), or after an `if` on the opposite whose body is `continue`. A
    condition on the run (`config.getoption`, `os.environ.get`), around the
    loop or inside it, can only leave actions out and changes nothing here,
    except one on a switch of the project's own (#23303): an option the same
    conftest declares by one long name with `action="store_true"` and no
    default other than `False` is off, and what the hook does only under it
    is left out, while `addopts` does not pass it, load a plugin (`-p`) or
    read an `@file`, and no chain conftest may set options: `config.option`,
    `setattr`, `pytest_cmdline_*`, `pytest_plugins`, a `pytest_*` hook or `*`
    from another module, or `config` handed on. A row that
    calls a project class holds an object of it and no mark, and the
    `monkeypatch` fixture sets no attribute before the tests are chosen. A
    `setattr` with a literal name counts for that name only.
    The collected list may be replaced by a comprehension or a local list
    that keeps every other item (the keep and drop split of the pytest
    documentation). An action on the opposite items, an item method such as
    `startswith`, any other write to the collected list, a second unguarded
    action or a redefined hook
    affects every test (#18887 review); a hook that only reorders or adds ordinary marks
    changes nothing unless a `-m` expression reads the added mark, a hook
    whose one statement removes the items of a file or keyword (#18521)
    withholds only those, and a
    conftest that names the hook only in a comment has no hook (#17966). The
    detailed report directs the reader to check collection with
    `python -m pytest --collect-only -q`.
    A path in `addopts` is where collection starts, in place of `testpaths`
    (#20399): a test file under one of the paths is collected and any other is
    not. A word counts as a path when it comes first, or follows a flag, an
    inline value or a value that a listed option takes (`--maxfail 1 tests/`).
    A path-like word after an option the adapter does not know, a bare word
    there that names a file or directory (`--reuse-db other`), a node id
    (`test_a.py::test_b`), a path that does not exist, `--pyargs` and an option
    that runs no test (`--collect-only`, `--setup-only`, `--setup-plan`)
    withhold credit.
    An undecorated `def pytest_ignore_collect` in a conftest is run on the
    names of the test file and of each directory between it and the conftest
    (#20476). The evaluation knows the path's name, stem, suffix and text
    end, string tests against literals, a compiled pattern that starts with
    literal text the name lacks, names the conftest binds once to a literal,
    and `if`, assignment and `return`. An option, environment, platform or
    version check is read both ways. When every answer is `False` or `None`,
    the hook does not withhold credit; a true answer, or any form outside
    this list, takes `pytest.collection(pytest_ignore_collect hook)`. In a
    conftest that names `pytest_plugins` the hook is not read, because a named
    plugin may hold another one.
    With no `python_files` option, the module's own name decides (#20122):
    pytest selects `test_*.py` and `*_test.py`, and unittest also selects a
    class in `test*.py` or a package's `__init__.py`, unless every base of
    that class is `object` or a plain class of the module and no `TestCase` in
    the module inherits it. A test in any other
    module, such as `tests/size_cases.py`, takes
    `pytest.collection(module name)`, unless another workspace Python file
    names the module together with the test's class or function, star-imports
    it, or names it beside a unittest loader call, or a `Makefile`, `tox.ini`,
    `noxfile.py`, `setup.cfg` or `pyproject.toml` above it names the module. Those keep the
    prior reading; they do not establish that the test runs. A test with this
    control is neither listed nor a limit when a collected test also reaches
    the owner (#20646); alone, it keeps the named limit. An
    `if __name__ == "__main__"` guard is not a runner. Known limits: a module
    that only a pattern selects (`discover -p "*_cases.py"` in a `Makefile`,
    `tox.ini` or `load_tests`) or only a CI workflow file names reads this
    control although it runs, and a docstring that names the module and the
    class keeps the prior reading.
    A `[tool.pytest.ini_options]` table makes `[tool.pytest]` a table too; with
    nothing else in it, that is one section, so a `python_files` it sets
    decides, as it does in `pytest.ini` (#22812).
    A class that replaces the check is controlled too (#20122): when the
    test's class, or a base in the same module that Python looks up before
    `TestCase`, defines an assertion the test uses, `fail` or another method
    that records its failure, or `run`, `__call__` or `_callTestMethod`, the
    test takes `test class that replaces the check or run method`. The
    definition keeps the credit when it always hands the values it received to
    `super()` or `unittest.TestCase`, is an `assertEqual` that asserts its
    two values equal or raises `AssertionError` when they differ, or is a
    `fail` that raises it (or `self.failureException`). A definition that
    compares item by item in a loop takes the control although it checks. A
    test's own helper methods are followed. A member bound under an `if`, a
    nested class, `setattr`, a base in another module, a write to
    `self.assertEqual` or `self.fail` in a method,
    `failureException = unittest.SkipTest`, `__getattribute__` and a `run` that
    patches the changed function around `super().run(result)` keep the prior
    reading. So does a test whose assertions all read as smoke checks, which
    hold no credit to withhold (a replaced `assertTrue`, #17331).
    `setup.cfg` and `tox.ini` are read as pytest reads them (#23420): a
    section header starts in the first column and may carry a comment, and an
    indented line belongs to the value above it, also when it starts with
    `[` (a bumpversion changelog entry). With no value above it pytest
    refuses the file, and the config is unevaluated.
    A `norecursedirs` entry with
    exactly one trailing `/` and no other `/` (`env/`) is read as the
    basename pattern without the slash. A plain relative path with an
    interior `/` (`tests/mypy_test_cases`: no glob metacharacter, no `\`,
    no empty, `.` or `..` segment) is evaluated as pytest's `*/<entry>`
    match: it excludes a directory whose config-relative path equals the
    entry or ends in `/<entry>`, and, because ancestors above the config
    directory are unseen, also a directory that is a tail of the entry.
    Every other `/`-bearing entry (`a/b/`, `/`, `env//`, `tests/*_cases`)
    still refuses the config as unevaluated. This
    deliberately over-withholds relative to pytest, whose path-pattern match
    likely excludes nothing for `env/`; it never grants credit. Not modelled, so credit is
    unchanged: the default `norecursedirs`, `-k`, `-m` and `--deselect`,
    `pytest_collection_modifyitems`, and command-line arguments. Known
    limits: `testpaths` is assumed to govern collection (an invocation that
    passes explicit paths bypasses it); a function-level `__test__` is not
    read; and a base class imported from another module is not resolved, so
    its `__test__` binding is unseen. A space-separated value of a known
    value-taking option (`--junitxml`, `--html`, `--log-file`,
    `--basetemp`, ...) is not treated as a positional path.
    A skip raised by setup code controls the test the same way (#17964): a
    fixture the test requests by parameter or `usefixtures`, an autouse
    fixture of its module, its class or a chain `conftest.py`, a
    `setup_module` / `setup_function` hook, a `setup_method` / `setUp` /
    `setUpClass` / `setup_class` hook of the test's own class, and a chain
    conftest's `pytest_runtest_setup` hook, when a top-level statement of
    that body, before any `yield`, calls `pytest.skip(...)`,
    `self.skipTest(...)` or `pytest.importorskip(...)` of a module that is
    not always present. The finding is `static_unknown` with
    `test_activation_unresolved`. The call may be a statement or the value of an
    assignment, an annotated assignment, a `:=` or a `return`. It may also sit
    in a `with` whose managers all come from a closed list that lets an
    exception out (`contextlib.nullcontext`, `open`,
    `tempfile.TemporaryDirectory`, ...), or in a `try` whose `finally` does not
    return and whose handlers name only builtin exceptions a skip is not
    (`except ValueError`); with a handler, the skip must be the first statement
    of the `try`, and neither the file nor the setup body may bind `open` or
    that exception's name (#21610). In an annotated assignment, a `:=`, a `with` or
    a `try`, `importorskip` counts for nothing, since the module may be installed,
    and `pytest`, `unittest` or the manager's module must be imported once at the
    top of the file. A skip under an `if`, under `contextlib.suppress`,
    `pytest.raises` or another manager, before a handler that may catch it, in a
    `finally`, or in a helper the setup code calls, a hook inherited from a base class, and a fixture
    the test does not run under control nothing. A test inherited from a mixin
    in another module is read under the module that collects it: the setup
    code of the module that writes the body does not run for it.
    A fixture name means the definition pytest runs: the nearest of the
    test's class, its module and each `conftest.py` upwards. A skipping
    fixture that a nearer one replaces controls nothing, unless its
    replacement requests its own name (`def gate(gate):`), directly or
    through another fixture. A direct parametrize value replaces the fixture
    of its name; an `indirect` one still runs it. A setup hook that a later
    `def` of the same name replaces does not run. A definition replaces the outer ones only when nothing later in
    its scope rebinds its name, no second decorator wraps it and its body
    does not call `getfixturevalue`. A name that a nearer class or module may
    bind in a way this read does not follow (an import, an `if`, an
    assignment, a base class) replaces nothing, so the outer skip still
    counts. `setup_module` in a conftest, `pytest_runtest_setup` in a test
    module and `pytestmark` in a conftest have no effect in pytest and
    control nothing.
    `pytest.xfail(...)` in setup code counts like a skip (#18278): it raises
    before the test body runs.
    Two skips outside the setup code itself do count (#22845): one in a helper
    of the same file that a top-level statement of the setup code calls, and one
    in a `setUp` or `setup_method` style hook inherited from a class of the file.
    A generator, a helper that skips only under an `if` or in a `try`, and a
    helper or base class of another file still control nothing.
    A hook counts only for the tests it runs before (#21955): `setup_function`
    for tests outside a class, `setUp` and `setUpClass` in no class that
    pytest runs by itself (`class TestA:` without a base), and `asyncSetUp` and
    `setUpTestData` in no such class and no direct `unittest.TestCase`. A
    class with any other base keeps all of these. `setup`,
    `asyncSetUpClass` and `asyncSetUpModule` run before no test. A hook that
    the file, or a conftest above it, also names outside its `def` counts for
    its whole class or file, because another hook may call it.

    A decorator can use a runner alias imported earlier in the chosen arm of
    a literal boolean `if`, or in a `try` whose handlers consist solely of a
    bare `raise`. To establish the alias, the suite must contain only imports.
    An import in a mixed suite still shadows an earlier binding of the
    same name. A two-import `try` can also bind `pytest` or `pytest.mark`
    before an optional import of a different name. A pass-only handler
    leaves that earlier binding in place when the second import fails.
    A handler that supplies a fallback, an unreadable condition, or an assignment
    in the suite cannot establish the alias through this rule (#6344).
    Later writes can shadow the alias before decorator evaluation. A direct
    assignment back to an imported runner name or attribute restores its identity.
    A top-level test whose first executable statement calls an imported
    `pytest.importorskip` is activation-controlled when module availability
    is unknown. An import of pytest itself or an always-present standard
    library module with a literal diagnostic reason leaves the test active.
    A minimum version can still skip an installed module. An optional
    import after an assertion or inside a conditional does not establish
    that all assertions in the test are gated.

25. **A property check pins no value.** A single `==` in an `assert`
    statement is a weak relational check, as a tautology is (rule 1), when
    one side is a call and the other side is either a call that appears in
    that call's arguments (`f(f(x)) == f(x)`, either order, at any depth,
    keyword and container arguments included) or a `for` loop variable that
    appears in them (`for n in range(1, 5): assert f(1, n) == n`; `async for`
    and tuple or list targets count, `while` loops and names bound outside a
    loop do not). The calls need not be the changed owner. Idempotence holds
    for any constant return and an identity over a loop variable holds for
    `n / 1`, so neither notices an edit. An independent expected value (a
    literal, `n * 3`, a name bound outside a loop) still pins, and so does a
    chain (`f(f(x)) == f(x) == 1`). Only the `assert` statement is read:
    `assertEqual` and helper forms keep their strength
    (`py-grid-returns-property`, `py-grid-arithmetic-property`, #9594; the
    `py-props-*` cases add the reversed order, a tuple loop target and a
    loop identity scored as gaps, and a chain, a literal expected value and
    a name bound outside the loop credited).

26. **A doctest example is a test only when pytest collects it and running it
    notices the edit.** With `--doctest-modules` in the `addopts` of the
    pytest configuration (`pyproject.toml`, `pytest.ini`, `tox.ini` or
    `setup.cfg`, first configuration wins), a `>>>` example in a changed
    module's function docstring is read as the assertion it states. When no
    pytest configuration exists at all (no `pyproject.toml` pytest table of
    either form), a `tox.ini` `[testenv]` `commands` line that is exactly one
    bare `pytest`, `py.test` or `python -m pytest` run carrying
    `--doctest-modules` is the same signal; the line must hold no shell
    operator, factor condition or substitution other than an empty
    `{posargs}`, and the same flag and target refusals apply (#4561). Only the
    literal `[testenv]` section is read, one command per line (a trailing
    backslash leaves a stray token and refuses the read); a factor or named
    section such as `[testenv:docs]` overrides `commands` for that
    environment alone, so it is not evidence that the default run collects
    doctests, and is a deliberate non-claim.
    Collection is refused when the configuration holds any flag that
    reshapes it (`--ignore*`, `--deselect`, `-k`, `-m`, `-o`, `-c`, `-p`,
    `--doctest-glob`, `--import-mode`, cache selectors such as `--lf`, and
    their attached short forms), a positional collection target, any option
    this reader does not model (`norecursedirs` among them), a
    `.pytest.ini`, `pytest.toml` or `.pytest.toml` file, a native
    `[tool.pytest]` table, a `testpaths` that leaves the module out, or a
    `conftest.py` on the module's path that mentions `doctest`,
    `collect_ignore`, a `pytest_` hook, `autouse` or `pytest_plugins`, or
    one directly under a root subdirectory that defines a `pytest_` hook or
    `pytest_plugins` (its fixtures and ignore lists stay in its own tree). A bare `pytest` invocation is
    assumed; the command line CI uses is unknown. A docstring is read only
    when it belongs to an undecorated top-level `def` defined once, every
    example is one `>>>` call of a bare name with literal arguments, the
    expected line is one `repr` of a string, integer or boolean (a trailing
    `#` comment on the `>>>` line is allowed and cannot hide the comparison), and no
    `# doctest:` directive, backslash (in the decoded docstring or its
    source), `...` or `<BLANKLINE>` appears; a module-level `__test__`, a
    star import or a binding of `len` disables the read. The example must exist
    unchanged in the old source, so a diff does not write its own oracle.
    An exact-value oracle alone does not say the edit is noticed
    (`truncate("abc", 5)` is `'abc'` before and after an off-by-one cut),
    so a closed evaluator runs the example on the old and the new function
    and keeps it only when the old result equals the expected value and the
    new one differs. A function it cannot run (anything beyond a single
    `return` over integer, boolean and printable-ASCII string operations, or
    a decorated one) leaves the example undecided: it is kept as an opaque
    comparison (`assert_doctest_output_matches(call, expected)`, an unknown
    custom helper), so the collected example reaches the owner and the
    finding abstains (`static_unknown`, `opaque_custom_assertion_helper`)
    instead of claiming no test path (#13869). When every opaque comparison
    among the related tests is such an example, the limit text names the
    unevaluated doctest instead of a custom helper (#17649). An example that calls another
    function is not read for the owner. Strings are capped at 4 KiB and
    expressions at 48 levels so a reviewed diff cannot exhaust the analyzer. A credited
    example advertises no verification command, because pytest has no node
    for the generated assertion. Every doctest pointer names its real file and
    the 1-based line of the prompt (`py-idioms-doctest-separator` credited,
    `py-idioms-doctest-short-input` stays a gap, #9619).
    Doctests may also start in a way this rule does not read: a
    `--doctest-modules` line of a root command file (`tox.ini`,
    `noxfile.py`, `Makefile` and the like) or of a `.github/workflows` file,
    or `doctest.testmod(..)` / `DocTestSuite(..)` with an argument in a test
    file. A changed function with a `>>>` example that calls it and no
    related test then abstains (`static_unknown`,
    `opaque_custom_assertion_helper`) and names that file; no test relates
    and nothing is credited (#23468).
    Text files are collected the same way through `--doctest-glob` (#17649).
    When `addopts` holds one or more `--doctest-glob` patterns (`=value` or
    the next token) and nothing else the refusals above name, the walk
    visits the text files under the root that a pattern matches as pytest's
    `fnmatch_ex` does (a pattern with no `/` matches the file name; one with
    a `/` matches the end of the path, `*` crossing directories; a character
    class or an absolute pattern refuses the read), skipping the directories
    pytest does not recurse into and refusing every file past 4096 visited
    entries or 32 matches. The `testpaths` and `conftest.py` refusals apply
    to each file. In such a file, an example `>>> name(...)` followed by an
    expected line is read when an earlier `>>> from <module> import name`
    line of the file, with no rename, parentheses or star, imports a
    function the changed module defines, and no later `>>>` statement
    rebinds the name. A `# doctest:` directive or a backslash anywhere in
    the file refuses it. The examples of one file share a namespace, so
    they are not evaluated. A prompt that refers to `pytest.skip` or obtains
    a fixture through `getfixture` withholds that file's examples. Mentions in
    plain prose, output, comments and strings do not withhold a file. The
    bounded walk and collection-hook checks are shared by all changed modules
    in the analysis. Each accepted example is kept as the opaque comparison above, and
    the finding abstains (`static_unknown`,
    `opaque_custom_assertion_helper`) instead of reading `no_static_path`.
27. **An assertion helper called through a re-raising wrapper is the
    helper's assertion.** A top-level test statement
    `wrapper(lambda: helper(args))` reads as `helper(args)` when `wrapper`
    is a def of the test's own module that is the module's only binding of
    its name, is not imported or rebound in the test, and has one plain
    parameter `fn` and a body of exactly one `try`. The `try` body is one
    statement, `fn()` or `return fn()`; there is no `else` or `finally`; and
    every handler is a bare `raise` alone, because a call before it could
    skip or exit (`pytest.skip()`, `sys.exit(0)`) and a path that returns or
    falls off the end swallows. A handler's exception type must be a name,
    a dotted attribute path or a tuple of those, because the type expression
    runs when an exception arrives (`except pytest.skip('x'):` skips). The
    wrapper's name may appear in its module only as its one `def` and as
    plain calls `name(`; an assignment, `global`, import at any depth, walrus,
    `case` capture, decorator, attribute or string mention could rebind it
    where the binding scan cannot see, and `import *`, `globals(`, `vars(`,
    `exec(`, `eval(` or `__dict__` anywhere refuses the module. Another
    file that patches the module (a conftest fixture, a plugin) is not seen,
    as for every helper this module resolves. The lambda takes no
    parameters, is the only argument, and its body is one call. A wrapper
    that swallows any exception (including after a partial re-raise, a
    conditional re-raise or a `finally` that returns), re-raises a different
    exception, never calls its parameter, takes more parameters, or is
    decorated, async, imported or bound twice is not read, and the call
    keeps its reading (`py-trap-wrapped-through` credited;
    `py-trap-wrapped-swallow`, `py-trap-wrapped-partial`,
    `py-trap-wrapped-conditional` and `py-trap-wrapped-finally` stay
    non-credited, #9619).

    Amended (2026-12-25, #20477): `from common import assert_equal` with an
    undotted module name resolves to `common.py` or `common/__init__.py` in
    the workspace root or in a directory pytest puts on `sys.path`: the
    nearest one without an `__init__.py` above the test file, and above each
    `conftest.py` in the test's parent directories. The name
    must be the only top-level module of its spelling in the workspace, and
    a standard-library name beside the test does not resolve, because the
    module that `sys.modules` already holds wins.

    Amended (2026-11-16, #13723): a wrapper that provably swallows the
    helper's failure makes that call hold no assertion. Wherever admission
    meets the call `wrapper(lambda: helper(args))`, it skips the wrapper and
    helper and walks only `args`. Using the call's result needs an `assert`
    or `raise`, which are assertion-like themselves. A test with nothing
    else assertion-like then completes as `extraction_complete_no_assertion`
    (a gap, not a limit). `helper` must be a def of the test module whose
    body, after a docstring, is only `assert` statements over its
    parameters, literals and plain operators, with plain positional
    parameters and no defaults or decorators. On plain operand values (the
    operator assumption every operator-based read in this spec makes; see
    the residual below) it then raises only `AssertionError`, or an error
    from an operator such as a `TypeError` after a type change. It calls
    nothing itself, so on plain operands it cannot reach a pytest outcome
    such as `fail` or `skip`,
    which derive from `BaseException` and escape `except Exception`. A
    wrapper that re-raises an operator's or the owner's `ValueError` or
    `TypeError` still lets a crash fail the test, which, as everywhere in
    this spec, is not a discriminating assertion. `wrapper` has the same
    parameter and `try` body requirements as above, with no `else`.
    Every handler, whichever exception reaches it, only re-raises bare,
    passes, returns nothing or a literal, or re-raises behind the
    `isinstance` guard below; a handler that asserts on an owner's
    exception is a check. It must swallow in one of two ways. In the first,
    a `finally` whose only statement is `return` of nothing or a literal
    discards the exception. In
    the second, there is no `finally`, and the first handler that catches
    `AssertionError` ends without raising. That handler is bare, or names
    `Exception`, `BaseException` or `AssertionError`, and it follows only
    handlers for builtin classes unrelated to `AssertionError`, such as
    `ValueError`, `KeyError` or `TypeError`. It ends with `pass`, `return` of
    nothing or a literal, or `if isinstance(<its bound name>, <unrelated
    builtins>): raise` with no `else`. Class names are bare names; a project
    exception class is not read. The wrapper's parameter and handler `as`
    names may not spell any of these classes or `isinstance`. Neither may
    the module bind, delete, declare `global`, capture in a `match`, patch
    or write through a dynamic namespace writer (`setattr`, `sys.modules`,
    `globals`, ...) any of these names; nor mention `builtins`,
    `__builtins__`, `__globals__`, `f_globals`, `f_locals` or `f_builtins`,
    have a star import or a walrus. The wrapper and helper
    must each be the module's only binding of their name, not imported, and
    mentioned only as their def and plain calls; the test scope must not
    shadow either. Re-raising `AssertionError` before a swallowing
    `Exception` handler, a handler that calls anything, a helper that calls
    `pytest.fail` or a function, and a lambda with a parameter all keep the
    call assertion-like. Residual, shared with every operator-based read in
    this spec: RIPR does not type the helper's operands, so an owner result
    whose own `__eq__` (or other operator dunder) raises a pytest outcome or
    an `AssertionError` subclass that an earlier handler, or the swallowing
    handler's `isinstance` guard, re-raises is not seen. The `finally`
    return form swallows both. Rule 23's inline swallowed `try` shares the
    same residual. Four trap rows move from `limited` to `gap`:
    `py-trap-wrapped-swallow`, `py-trap-wrapped-partial`,
    `py-trap-wrapped-conditional` and `py-trap-wrapped-finally`.

28. **numpy.testing and assertpy equality helpers are the equality they
    run.** `numpy.testing.assert_array_equal(a, b)`,
    `numpy.testing.assert_equal(a, b)` and
    `assertpy.assert_that(a).is_equal_to(b)` fail exactly when the two
    operands differ, like `assert a == b`. Diff analysis and complete native repo
    analysis use the same helper proof. Comparing a result to another value derived
    from the same owner remains a relational observation (rule 25). This includes
    a local alias of the callable, a value written to the expected container
    entry, and a forwarder that imports the owner under an alias. In a literal
    tuple or list assignment, each target takes its corresponding value.
    Extraction still assigns these helpers
    `unknown`, `unknown_custom_helper` (rule 3), because the name alone does
    not say whose helper it is. A pass over the test file then reads such a
    call as `assert a == b`, `exact_value` / strong, only when all of these
    hold. The call is `a`, `b` as exactly two positional operands (keywords
    only `err_msg`, `verbose` and `strict` for numpy; none for assertpy,
    and the chain is `assert_that(a).is_equal_to(b)` and nothing more). The
    head name (`np`, `numpy`, `npt`, an imported `assert_equal` or
    `assert_that`) resolves, through a top-level `import` or
    `from numpy.testing import` / `from assertpy import` of the same file,
    to that library's function, and is bound exactly once in the file;
    relative and star imports and a second import of the name resolve
    nothing. Both analysis modes also check the project, test collection and
    configured pytest import roots. A local module or package that could supply
    the library leaves this helper unknown, including when the test file's facts
    were cached before the local module appeared. No name after the head
    (`np.testing = fake`) and no
    `is_equal_to` is bound anywhere in the file. The head is otherwise used
    only as `head.` (a module alias) or `head(` (an imported callable), so
    it is never stored or passed along, and `np.testing` is only dotted
    into. No line that patches, mocks or `setattr`s mentions the library or
    the helper, and `globals`, `locals`, `vars`, `exec`, `eval` or `__import__` as a
    word (so `exec (...)` with a space is refused like `exec(...)`), or
    `__dict__`, `__code__`, `sys.modules`, `importlib` or `import *` with any
    spacing, anywhere refuses the file. The call is not under a `with`, `try` or `match`, where it may
    be expected to fail (`with pytest.raises(AssertionError)`). A numpy
    helper with a scalar literal operand (`assert_array_equal(f(), 3)`; numbers, including signed,
    parenthesized and arbitrary-width `0x`/`0b`/`0o` integers,
    `True`/`False`/`None`, and string literals of any prefix, triple-quoted or
    implicitly concatenated) is
    not read either: numpy broadcasts the scalar, so the call passes for
    `[3]` as well as `3` and a shape change goes unseen (assertpy compares
    with `==` and is unaffected). The credit is a diff-mode pass: repo-mode
    exposure analysis keeps the rule 3 reading (#10945). The reported
    oracle text stays the call as written; the equality gates (rule 4, the
    tautology and wrapped-argument gates) read the equivalent comparison.
    `assert_allclose`, `assert_almost_equal`, `assert_array_almost_equal`,
    `assert_array_less`, an `np` or `assert_that` the file did not import
    from the library, a project-local fluent helper (example 11), a name
    renamed away from `assert_array_equal` or `assert_equal`, and a helper
    re-exported through a project module keep the rule 3 reading. Another
    file that patches the library (a conftest fixture, a plugin) is not
    seen, as for every helper this module resolves
    (`py-numpy-assertpy-equal-to` and `py-numpy-assert-equal-import`
    credited; `py-numpy-allclose-tolerance`, `py-numpy-under-raises`,
    `py-numpy-shadowed-np`, `py-numpy-patched-helper` and
    `py-numpy-tautology` stay non-credited, #10936).

29. **Bounded integer dunder truthiness.** For a sole-line replacement in
    `__bool__`, a bare `assert Class(integer)` (optionally `not`) is an exact
    discriminator only when its condition holds before and fails after the
    edit. The module must contain one plain, undecorated class without bases;
    methods have no decorators, defaults or annotations and are limited to
    `__init__` and `__bool__`.
    Its constructor is one `self.field = parameter` and
    `__bool__` is one return comparing that field to a signed 64-bit integer
    literal with `==`, `!=`, `<`, `<=`, `>` or `>=`. Both old and new predicates
    must resolve on the same field. The test module contains one import and
    one argument-free, undecorated function without annotations or defaults;
    literal docstrings are allowed. This capability is limited to explicit
    `--diff` input's live source view; default/`--base`, `--worktree` and immutable
    candidate subjects retain abstention. A committed-content overlay also
    refuses credit: a physical audit cannot exclude committed writers or import
    artifacts deleted or truncated on disk. A truthiness-only physical audit must find
    exactly those two nonempty, ASCII Python sources with bytes matching the
    parsed view. Empty package initializers are allowed. It inspects every
    directory, including generated, excluded and hidden paths, within 512
    entries and 16 levels; a third Python source, local bytecode/native/import
    artifact, symlink, non-ASCII path, incomplete read or traversal/type error
    refuses this credit. The audit is a bounded current filesystem observation,
    not a change to the general walker or a hostile-race guarantee.
    Pytest configuration files in the workspace or its bounded ancestor chain
    also refuse credit, because collection settings and options are not
    interpreted by this audit. Environment options, external plugins and
    explicit pytest command-line selection are not audited. Assertions with
    message expressions refuse credit because those expressions run on failure.
    The physical observation cannot be reused through `explain/context --from`:
    artifacts carrying this credit refuse with `check_artifact_unusable` and
    direct fresh analysis; other artifact findings retain their existing contract.
    The selected function's sole statement is that assertion,
    the class import identifies the exact owner module, and no fixture, implicit
    setup, activation control, edited test, rebinding or known foreign write
    can replace the class, constructor, method or field. Other types and wider
    object behavior retain the existing abstention. In particular, `Money(1)`
    and `not Money(0)` do not distinguish `!= 0` from `> 0`; `Money(-1)` does
    (#9795). This does not broaden equality guards, properties or `__str__`.

    Owner-resolved credit (#9814): `f(g(x)) == g(x)` discriminates a change
    to the bare function `f` when `g(x)` is independent, although rule 25
    demotes the assertion at extraction. Extraction records the outer callee
    when `f` takes the shared call as its sole argument and does not appear
    inside it; a finding whose owner is exactly that module-level function
    reads the assertion as an exact value check. Every other owner, including
    `g`, keeps the demotion, so a constant edit of `g` still reads
    `weakly_exposed`. The `py-nested-independent-outer-owner` corpus case
    retains the credit; `py-nested-repeated-inner-owner` and
    `py-nested-idempotent-owner` retain the negative controls.

30. **A coarse projection of the owner's result pins no value.** An
    assertion credits a changed owner only when it reads the result itself.
    When every call of the owner in the assertion sits under a projection
    that an edit commonly leaves unchanged, the assertion keeps its
    `exact_value` kind but earns no `exposed` credit (`weakly_exposed`, the
    same fail-closed reading as an opaque wrapper): a comparison, `is` or
    `not` result used as a value in an operand (`assertEqual(f(2) > 0, True)`,
    `assertEqual(f(2) is None, False)`), a numeric remainder (`assert f(3) % 3 == 0`; string formatting is not one),
    `.__class__` or `.__name__` of the result, `len(str(f(x)))` or
    `len(repr(f(x)))`, and `len(...)` directly over the owner's result (through
    `list`, `tuple`, `sorted`, `reversed`) when the edit replaces only the element
    expression of a `yield` or comprehension, so the element count cannot
    move. A direct operand beside such a read (`assert f(3) == 6 and f(3) % 3
    == 0`), a top-level `>` boundary, other arithmetic and a `len` over an
    edit that can change the count keep their verdict. A first `==` operand
    that holds the owner's value at an input the edit leaves fixed is a
    separate problem and is not read here. The walk follows comprehensions,
    generator expressions, set and dict literals, conditional expressions and
    lambda bodies, so `assert all(f(2) > 0 for _ in xs)` is coarse while
    `assert [f(x) for x in xs] == [6]` is a direct read. A shape the walk does
    not follow that mentions the owner counts as a direct read: the demotion
    needs proof that every owner call is coarse, so an unknown shape never
    invents one.
    A value-collapsing wrapper is coarse only for the edit it provably hides
    (#17968): `sorted(f(x))` (no `key=` or `reverse=`) when the edit permutes
    the top-level elements of one list, tuple or set display and changes
    nothing else on the line, and no element's value is a set or dict
    display, alone or inside a tuple or list display (sets order by subset,
    so `sorted([{2}, {1}])` keeps the input order, #19496; a display that
    is an operand, as in `1 in {1}`, yields a bool and still sorts),
    `set(f(x))`/`frozenset(f(x))` when it also
    repeats or drops elements of that display, a case folder (`.lower()`,
    `.upper()`, `.title()`) when the edit changes only the ASCII case of
    string-literal text (swapping one case method for another, such as
    `.lower()` to `.casefold()`, is a code edit: they disagree on `ß`), and `.strip()`, `.lstrip()`, `.rstrip()` (no
    argument) when the edit changes only the whitespace at the matching edge
    of a returned string literal that is the whole value or the first or
    last operand of a plain top-level `+` concatenation of names and
    literals (`s + ' '` to `s + '  '`; not `' ' + s or 'x'`, `' ' + g(s)`
    or `s[1:] + ' '`). The display must be the whole returned or yielded
    value; a display inside a slice, call, method call or assignment
    (`[a, b][:1]`, `list(zip([a, b], xs))`, `[a, b].pop()`) is only part of
    the value, and so is one under a wrapper call (`sorted([a, b])`), since
    the module can rebind the wrapper's name.
    Each collapser applies only to the bare owner call (`sorted(f(x))`, not
    `sorted(f(x)[:1])`, where a reorder changes which elements are kept). A
    case edit counts only when every literal on the line is returned text,
    not a key or call argument (`d['Key']` to `d['key']`). A format string
    that is the whole value (`"..." % args`, `"...".format(args)`, `f"..."`)
    counts when only letters outside its fields change (#20313): `'%s has
    items' % x` to `'%s has Items' % x`, not `'%s-a' % x` to `'%S-A' % x`
    or `f'{k} a'` to `f'{K} a'`, whose case picks another conversion or name
    (#19496). Any other line with a `%` operator is not a case edit,
    and a literal holding an escaped backslash is never a whitespace edit.
    A bare tuple return (`return a, b` to `return b, a`) is read as the
    tuple display it evaluates to.
    A function owner whose changed line is one argument of its `return
    <Class>(..)` builds an object, and a member of that object which cannot
    read the argument shows nothing of the edit (#20390). An assertion earns
    no credit when it reads the result, by call or by a local bound once to
    it, only through such members (`user.label()`, `user.name` for a changed
    `role=`). The class must be a top-level one of the owner's module with
    no base and its own `__init__` that stores the argument as it is, a
    `@dataclass` without `__post_init__`, or a pydantic `BaseModel` without
    a validator when the new value is a literal of the declared type. A
    method counts as reading the argument when it names the attribute, uses
    a member that does, or passes `self` on. Both values must be names,
    literals or `and`/`or`/`if` over them, so the edit cannot make the call
    fail. A class from another module keeps its reading. The credit also
    stays when any test of the run may notice the edit: it reads a member
    that reads the argument, names a function that runs the owner, or uses
    the owner's result in another way.
    A builtin over one element of the result (`sum(f(x)[0])`, or two
    constant subscripts for a deeper part) is coarse for an edit inside one
    element of the returned display, comprehension or dict value (#20425),
    when the subscripts reach exactly the part that changed: `len` when the
    part keeps its element count or the subscripts stop above it, `sum` (at
    most a numeric start) and `sorted` (with or without `reverse=`) when the
    part's elements only change order, `min`, `max`, `set` and `frozenset`
    when it keeps the same distinct elements. An index that picks another
    element reads what did not change. The part's elements must run no code.
    `sorted`, `min` and `max` keep the credit when an element or an
    asserted argument holds a set or dict display, and a `sum` of three or
    more keeps it when the call passes a float literal, whose rounding can
    follow the order. Known gaps, still `exposed`: a changed value that the
    builtin happens not to show (`min((a, b + 1))` when `a` is smaller), and
    a top-level change of length read through an unchanged element.
    `assertCountEqual(f(x), ..)` hides the same permutations as `sorted` but
    still counts repeats. A permutation counts only when every element runs
    no code of its own (no call, subscript, `await`, `yield`, `:=` or
    f-string field; an attribute read or operator that runs a dunder method
    is a known limit):
    with `it = iter([1, 2])`, `[next(it), next(it) * 10]` and its swap
    produce different values. An
    operand swap (`a - b` to `b - a`), a call-argument or dict-value swap, a
    nested reorder, interior whitespace and an identifier's case are value
    edits, so the wrapper keeps `exposed`; a dict display is never a
    reorder. A dict read through a method such as `sorted(f(x).items())`,
    and `sorted(.., key=..)`, stay `weakly_exposed` under the older
    opaque-wrapper rule for every edit, not because of this one. Known
    gaps, unchanged from before and still read `exposed` for an edit the
    wrapper hides: a character reorder inside one string under `set(..)`, and a
    conditional permutation (`return [a, b] if c else [b, a]`). Known
    lost credit under `sorted` (#19496), since the order depends on runtime
    values: elements that are names bound to sets or frozensets, a float
    `nan` among the elements, and equal elements of different identity read
    with `is` (`sorted([1, True])[0] is True`); and, for
    whitespace, an edge literal that is parenthesised, followed by a
    comment, repeated, inside an f-string, `%` format, implicit
    concatenation or conditional, or under `.strip(..)` with an argument. Wrappers whose effect depends on
    values the static read cannot see fail closed for every edit, including
    ordinary value edits (a known false gap, accepted over a false
    `exposed`): `min`/`max` with a numeric literal and a bool-returning
    method (`.startswith(..)`, `.isdigit()`). A literal slice (`f(x)[:3]`)
    and a `%` format with a precision (`"%.1f" % f(x)`) keep their verdict:
    `assert f(0)[:2] == [1, 2]` catches `[1, 2, 3]` becoming `[9, 2, 3]`,
    so withdrawing credit for every edit would mark a discriminating test
    weak. Reading which indices or digits an edit touches is left open on
    #17968.
    A line that returns (or `yield from`s) one expression in another order or
    container hides from `sorted`, `set` and
    `assertCountEqual` too (`order_edit.rs`, #23231):
    `return sorted(xs)` to `return list(xs)`, `return xs`,
    `return sorted(xs, reverse=True)` or `return list(xs)[::-1]`. Both versions
    must hold the same expression under nothing but `list`, `tuple`, `sorted`
    with at most a literal `reverse=`, `reversed` and `[::-1]`, the last two only
    over a value the line itself makes a list or tuple, and the module must not
    bind those names. When only one version sorts, `set` and `assertCountEqual`
    do not hide it (`[1, "a"]` raises), except `set(f(x))` compared with a set
    display of numbers or of strings. The rule applies to a module-level function
    whose every call the related tests make themselves, each in an assertion that
    reads both versions alike: a caller, a `join` or a `pytest.raises` that may
    show the order or the error keeps the credit everywhere.
    A whole-object `==` is coarse when the changed line is a one-line
    `return C(...)` whose changed arguments bind only fields that the
    equality of `C` leaves out (#20314): `field(compare=False)` in a plain
    `@dataclass`, or a field that a hand-written `__eq__` never reads. It
    applies to `assert f(x) == C(...)` and `assertEqual(f(x), C(...))` over
    the owner call itself, in either order. `C` is a class of the owner's
    file, bound once, without bases, a construction or attribute hook, or
    `__post_init__`; a hand-written `__init__` stores the parameter in one
    field and uses neither again; and `__eq__` reads its operands only
    through those fields, `isinstance` or `type`. A changed argument that may
    newly raise (`token + ".1"` to `token + 1`), a read of the field, a
    result or expected value held in a local, and any other assertion keep
    their verdict.
    `list(...)`, `tuple(...)`, `sorted(...)`, `set(...)` and `frozenset(...)`
    directly over the owner's result are coarse when the edit changes only
    the container type of the whole returned value (#17642): it adds, removes
    or swaps one `list(...)` or `tuple(...)` around that value, or turns a
    `[...]` display with a top-level comma into a `(...)` display or back.
    The wrapper discards that type, so `assert list(tail(2, xs)) == [2, 1]`
    passes on `seq[-n:]` and `tuple(seq[-n:])` alike. Adding `set`,
    `frozenset` or `sorted` in the edit is not type-only (they dedupe or
    reorder). A conversion of part of the value (`list(x) + [1]`), of a local
    or of a yielded element is not read, since code around it or the
    assertion can still see the type. Any other edit keeps the wrappers
    transparent.
    `len(f(x))` and a literal index `f(x)[1]` or `f(x)[-1]` directly over
    the owner's result are coarse when the changed line is an `if` or `elif`
    condition that only chooses between returned list literals (#20316): the
    owner's body, after an optional docstring, holds nothing but
    `if`/`elif`/`else` blocks and `return [...]` statements, returns on every
    path, and every returned list has the same number of plain elements.
    The length is then the same whichever list comes back. An index is
    coarse only where every list holds the same parameter or the same
    literal, so `assert tier(5)[1] == 5` passes on `["gold", n]` and
    `["base", n]` alike while `tier(5)[0]` keeps its verdict. A decorator,
    any other statement, `:=`, `await`, `yield`, a starred element, a list
    of another length, a slice or a computed index keeps the verdict. So
    does an edited condition that may raise where the other one does not
    (`n[0] > 5` to `n[1] > 5`): the two conditions either compare the same
    two operands, or hold only names, constants and comparisons of them. A
    condition whose call changes a shared parameter in place on one path
    only is not modeled.

31. **A nested def is reached through its enclosing call only when the enclosing
    body calls it.** A def nested in a function is its own owner
    (`outer.inner`). A test that calls only `outer` is related to a changed
    `outer.inner` (by call, by name token or by import of `outer`) only when
    the statements that run with `outer` call `inner` by name, spaced calls
    included. The nested defs and classes inside `outer`, at any depth through
    `if`, `with`, `for`, `try` and `match` blocks, are not part of those
    statements, and neither is the body of a `lambda` anywhere (found in the
    syntax tree, so the word inside a string does not count), so a call from
    the nested body itself, from an unused sibling def or from a lambda is not
    an edge. The decorators, defaults, annotations, return annotations and
    class bases of a nested declaration are evaluated with the enclosing body
    and still count. A body that rebinds the name (assignment, walrus, `for`, `as`,
    `import`), a name defined more than once in the enclosing body, and a def
    that is only returned or passed are fail-closed: they give no reach. A direct test call of the nested name is
    unchanged. Reach is a call path; credit needs a result path. When every
    call the enclosing body makes is an expression statement of its own
    (`inner()` on a line by itself) and the name is never referenced any
    other way (`return inner`, `register(inner)` and `x = inner` let a caller
    run it later) anywhere in the enclosing body, deferred lambda and
    sibling-def bodies included, the nested function's result reaches
    nothing the enclosing function returns. An overloaded operator or a
    caught division error can still affect the enclosing result. For a
    plain return with no calls, binding, suspension or yield, the finding
    is `weakly_exposed` when both sides are literal results or the single
    return expression evaluates on every observed scalar binding before
    and after the edit. The missing discriminator asks for an assertion
    on a value computed from the result of `outer.inner`.

    When the source is available, the guarded-arm reader also checks the
    nested call sites against the **enclosing** function's observed inputs
    (#19169). If every call site is excluded, the gap names the input
    condition. An entering call that passes its result on keeps its credit.
    Calls that only discard their result or bind it to an unread local
    can also leave predicate and assignment edits unobserved. This check
    accepts simple local assignments, conditionals and returns, including
    `isinstance` checks against intact scalar builtins. It declines unknown
    calls and possible writes through shared objects on either side of the
    edit. For these additional cases it requires scalar arguments and
    declines arithmetic and unresolved names. User-defined comparisons
    can mutate shared objects and the parent can catch evaluation errors.
    The call-site reader requires direct references and handles up to
    sixteen calls. A live call whose result is returned, passed on or
    asserted keeps the credit, and so does a related test that calls the
    nested name itself. The chain is followed from the outermost enclosing
    def: a def nested two levels deep is reached only when each enclosing def
    calls the next. When that outermost def is a method (#19075), a test
    reaches the nested body through the method's own call shape (`box.run()`
    on a receiver or `Box.run(box)` through the class), never through the
    bare name of a same-named module function (#19074); a method that only
    defines the nested def, or a method no test calls, gives no reach. Credit
    then follows the method's bound-receiver rule (the test must bind a
    receiver to the class and not assert the method on a foreign receiver),
    and the class and method names are not identity tokens of the nested
    function itself.
    A test that uses the nested function's name as the module's own function,
    class or object (`lib.app()` beside a nested `app`) is no test of it
    (#21882). The relation stays when the module's name may run the nested
    function: `app = make()`, a function that calls the factory, an object
    the module fills with its result, or a binding that cannot be followed
    (a relative or star import, `getattr`, `globals`). It also stays when
    that name reads a value or class in which the enclosing definition may
    leave the nested function (`CACHE['x'] = app`, `global INNER`, a
    registering decorator, a base class), and when the test binds the name
    itself, looks a name up at run time or uses another name that may lead
    there.
32. **An assertion helper called as a module attribute reads like an
    imported helper only when the module binding is provably stable**
    (#13629). A call statement `module.helper(args)` substitutes `helper`'s
    single straight-line assertion, exactly as `from M import helper` does,
    when `module` is bound by exactly one import in the test file and that
    import names a workspace module file: `from . import conftest`, a
    relative import inside a nested package, `from pkg import helpers` or
    `import pkg.helpers as helpers`. It stays unresolved (no assertion) when:
    any other import, `del`, assignment or walrus binds `module` anywhere in
    the test file; the test file assigns or deletes the helper attribute; the
    test file or the helper's own module has a star import, a walrus, or names
    a patcher or dynamic namespace writer (`patch`, `setattr`, `globals`,
    `sys.modules`, ...) anywhere, which covers module-level patches, autouse
    fixtures and decorators; the package `__init__` binds the same name by
    assignment, def, import or star import; the import is an undotted absolute
    module (`import conftest`, `import conftest as c`), which resolves through
    `sys.path`; a relative import escapes the package; or the call passes
    keyword arguments. Over-refusal is accepted: a wrong substituted assertion
    would be a wrong credit.

33. **A name the test package binds by import reaches what it binds**
    (#13927). `from . import X` (or `from P import X`, or `as alias`) where
    `X` is not a module file or directory of package `P` reads as the import
    `P/__init__.py` performed to bind `X`: `import tomli as tomllib` there
    makes `from . import tomllib` in a test read as `import tomli as
    tomllib`, and `from M import Y as X` there reads as `from M import Y`
    under the test's local name. Every reach and oracle reader then sees the
    same evidence the direct import gives. The initializer must be read and
    parse and bind `X` exactly once, through one unconditional top-level
    import statement with one alias binding that name (counted by the name
    Python binds, so `import a as X, X.sub` binds `X` twice, and an
    unaliased dotted `import X.sub` is refused); up to three package
    initializers are followed, each a package of the test file's own
    package chain (its directory and each parent while it has an
    `__init__.py`). A dotted name is read from the workspace root, and pytest
    imports a test package from the parent of its topmost package, so a
    root-relative spelling is the package Python imports only when it is one
    of those directories (pytest's default prepend import mode; an ini
    `pythonpath`, append or importlib mode, or an installed package of the
    same name are not modelled). The import keeps its unresolved reading (no link)
    when: the package is outside that chain, or its first name also names
    another directory on the test's path (`tests/project/tests/...`, where
    another import root can carry `tests`); the
    initializer is missing, unread or unparsable; `X` is also bound by an
    assignment, `def`, `class`, loop, `with`, `del`, `try`/`if` branch or a
    second import, or only inside such a branch; the initializer has a star
    import, a `match` or `type` statement at any depth the module body
    executes (outside `def` and `class` bodies), or names a dynamic namespace
    writer anywhere, even in a comment, as an identifier token so spacing
    (`vars ()`) cannot hide it (`globals`, `locals`, `vars`, `exec`, `eval`,
    `setattr`, `__dict__`, `global`, `__getattr__`, any `modules`; any
    token containing `setattr`, `delattr`, `globals`, `locals`, `frame`,
    `import_module`, `importlib` or `runpy`; `__import__`), a walrus `:=`,
    a non-ASCII character (Python NFKC-folds identifiers), `X` as an
    attribute anywhere (`.X`, as in `tests.X = other`, which replaces the
    package attribute through any receiver), or any top-level statement
    besides the binding import that is not a docstring, `pass`, an
    `__all__` of string literals, or an absolute import of a module that
    is not in the workspace (at the root or under `src`): a call, a `def`
    or `class`, or an import of workspace code can run code that writes
    the attribute; any other read workspace module (test module, conftest,
    helper), read by its code tokens so comments and plain strings do not
    count, spells `.X` or a non-ASCII attribute, has an f-string the
    initializer rule would refuse, or has a reference writer (`setattr`,
    `delattr`, `__dict__`, `vars`, `globals`, `locals`, a frame, `exec`,
    `eval`, `modules`) at all, since its target can be computed
    (`sys.modules[__package__]`), or names the package as an identifier,
    spells `.__class__`, uses `__import__`, `builtins`, `meta_path`,
    `path_hooks`, `reload`, `patch`, `monkeypatch`, `gc`,
    `get_referents`, `get_referrers`, `get_objects`, `ctypes`,
    `__globals__`, `f_back`, `tb_frame`, `__path__`, `__spec__` or
    `submodule_search_locations`, `path_importer_cache` or `FileFinder`
    (a search-path or finder edit lets an import load another `X`), or
    has a string that is `X` or has it as a dotted component after the
    first (`".X"`, `"pkg.X.sub"`), a string equal to
    the package or a dotted path under it, or one containing `setattr`,
    `delattr`, `__dict__`, `__class__`, `__import__` or `__path__`. Not modelled, as for every
    directly imported module: modules the bounded read skipped, code inside
    installed packages, and a write through a reference and attribute name
    both computed at run time (`importlib.import_module` of a built name
    then a built dunder lookup), which can equally patch a directly
    imported module's function; or `P`
    has a submodule or subpackage named `X`, which an import elsewhere could
    load over the binding. A followed `from M import Y as X` is a rename
    the package re-export reading does not follow; it is followed here
    because the test names the bound `X` itself. This runs after the rule 32
    helper substitution, which keeps its own module-attribute rule, and
    fixture definitions' imports are not rewritten.

34. **An edited member of a literal membership collection needs an input
    equal to that member** (#15632). The rule only withholds `exposed`; it
    never credits and never moves another verdict up. It reads the parsed
    owner module on the new side and on the old side (the new source with
    the changed line restored) and engages on the one `<subject> in
    <display>` or `<subject> not in <display>` comparison whose lines
    include the changed line and whose members differ, wherever it sits in
    the changed statement: an `if`/`elif`/`while` condition, an `and`/`or`
    compound, `not (...)`, a parenthesized test, a one-line `if`, a
    `return`, an assignment, or a display spanning several lines. The
    display is a tuple, list or set of scalar literals (numbers,
    `True`/`False`, `None`, plain strings without escapes), at least one
    member is kept, and the subject text and operator match on both sides.
    When the changed line also edits code outside the display (`and` to
    `or`, added `not` or parentheses, a one-line `if` whose body changes),
    or some member on either side is not such a literal (`"\t"`, `1e0`,
    `0x1`, a name, `b"y"`), the change reads `weakly_exposed` without
    reading rows, naming the first readable altered member when there is
    one. A removed-only line inside a multi-line display is read from the
    old file and the new one: the old comparison holding the line pairs with
    the new comparison whose members are the old ones without the line's
    elements, and the same hit rule applies; when no such new comparison is
    found the change reads `weakly_exposed`. The subject is
    a bare owner parameter `p`, or `p.lower()`, `p.casefold()`,
    `p.upper()`, `p.strip()` or `str(p)`. The altered members are those
    present on one side only under Python equality (`True == 1`,
    `False == 0`, `1 == 1.0`): a removed member, an added member, or both
    for a changed one. A strong related call row hits an altered member
    when its literal input equals the member and the old and new membership
    results for that input differ; a compound condition may still not flip
    on that input, which the rule accepts because it never credits by
    itself. A string input counts under a case normalization of the
    parameter (`val = val.lower()`, `.casefold()`, `.upper()`, before the
    comparison and outside any loop) or a transforming subject only when the
    transform leaves it unchanged (for `strip`, an ASCII string with no
    surrounding whitespace); a non-string counts under a normalization only
    when each normalization line sits directly under
    `if isinstance(<subject>, str):`, and never under a transforming
    subject. Any other rebinding of the parameter before the comparison, a
    walrus or `;`-separated statement binding it on the comparison line, any
    rebinding inside a loop around it, and any rebinding after a `while`
    comparison places no input. A plain `val = val in (...)` assigns after
    the comparison reads the call input, so it keeps the input. Every altered
    member needs a hit (one of the two, when the edit writes a single member
    over another at the same place, #21441), or the change reads
    `weakly_exposed` with the first
    unhit member named as the boundary discriminator (`val == "y"`),
    including when no strong row binds a literal, some strong call goes
    unread, or the rebinding is not modelled. A changed line that holds
    only literal elements inside a display an `in` comparison owns, whose
    old side cannot be paired (the restored old source does not parse, or
    its comparisons do not match the new ones), reads `weakly_exposed` the
    same way. Removing `1` while `True` stays alters nothing, so a row
    passing `1` never hits it. A subject that is a local the owner binds
    once, before the comparison, to `os.environ.get(...)`, `os.getenv(...)`
    or `os.environ[...]` (optionally followed by a method chain, and with
    nothing else on the right-hand side) takes the value tests set through
    `monkeypatch.setenv` or `mock.patch.dict(os.environ, ...)`, which no
    owner call carries. When members are altered and at least one is kept,
    the related tests' text (bodies, decorators, attached fixtures and
    same-file helpers) is read for the altered members as literals, ignoring
    letter case. A member no test spells, and the read's own default does not
    supply, is named and the change reads `weakly_exposed` (#17643). When a
    value reaches the test from text this read does not follow (a named
    table, `HTTPStatus.X`, an imported builder, a computed value), the change
    reads `weakly_exposed` and no member is named. When every altered member
    is spelled the rule does not engage, so writing the advised case clears
    the finding (#17706). A subject that is a plain attribute of an owner
    parameter other than `self`/`cls` (`response.status_code`) takes its
    value from the object a test builds and is read the same way. Its member
    is named only when every owner call builds the object in place from a
    class of the owner's module that stores one constructor argument in the
    attribute; for any other object the change reads `weakly_exposed` and no
    member is named (#17686). Not engaged, so the existing verdict stands:
    a whole-collection replacement (no member kept) with nothing else on the
    line changed, a non-literal or computed display (`TRUTHY + ("t",)`, a
    named constant), a binding whose right-hand side can select a value
    other than the environment read (`os.getenv("X") if from_env else
    supplied`, `or`, an operator), a subject that is not a parameter, such an
    environment-read local or such a parameter attribute, or one of the
    transforms above (an alias bound from the parameter, `self.attr`,
    `p.a.b`, `cfg["key"]`), and an owner source that does not parse. The membership
    rule does not govern `match` arm patterns. See RIPR-SPEC-0260 and #15691
    for match-arm evidence.
    A computed left operand (`value % 100 in (11, 12, 13)`; #18094) engages
    when it is arithmetic (`+ - * // %`, unary minus, a call) that names
    exactly one owner parameter. Integer arithmetic of that parameter with
    integer literals (`p % N`, `p // N`, `p + N`, `p - N`, `p * N`,
    `abs(p)`, nested) is evaluated with Python semantics, floor division and
    modulo included, so `-13 % 100` is `87`; a strong row hits an altered
    member only when its literal integer input evaluates through the operand
    to that member and the old and new membership results differ. Any other
    expression of the parameter (`len(p)`, `p ** 2`, `p / 100`, a zero
    divisor, a constant name) places no input, so every altered member reads
    as missing and the change reads `weakly_exposed` naming the first one
    (`value%100 == 13`). The parameter must be unrebound before the
    comparison, or rebound only by one-target assignments of integer
    arithmetic of itself (`number = abs(int(number))`, the forms above plus
    `int(p)`; #20617) that stand directly in the owner's body outside any
    loop. The input is then evaluated through each assignment in order, for a
    bare parameter subject too. A normalization or any other rebinding places
    no input. When no input can be placed for either reason, the advice says
    ripr will keep reporting the change after the test is added and names the
    test run on the old and the new code as the check.

35. **A changed literal argument of a short-circuiting local closure needs a
    call that reads it** (#18096). The rule only withholds `exposed`; it never
    credits. It engages on a one-token edit that changes one scalar literal
    passed as the sole argument of `name(<literal>)`, where the owner holds
    one top-level `def name(p)` whose body is a single `return <guard> or ...`
    (or `and`), the guard is `Z`, `not Z`, `Z is None` or `Z is not None`, `Z`
    is an owner parameter that is never rebound (no assignment, loop target,
    `with`/`except` alias, walrus, `global` or `nonlocal`), and `p` does not
    appear in the guard. Every strong related call must bind `Z` (by argument
    or default) to a literal that settles the connective: a true guard for
    `or`, a false one for `and`. The closure then returns before it reads its
    argument, so old and new calls give those calls one result, and the change
    reads `weakly_exposed` naming the unsettled guard (`not (user is None)`).
    A call that binds `Z` to a name or object, a call no row reads, a guard
    over the closure's own argument, a longer closure body, a module-level
    callee, or an owner that rebinds `Z` keeps the existing verdict, so a test
    whose `user` object tells the two arguments apart still reads `exposed`.
    The call must resolve to that closure at the edited position (#19111).
    A comprehension target or lambda parameter that binds the same name
    inside its scope prevents this downgrade. A comprehension's first
    iterable and a lambda's defaults run in the surrounding scope.

    A single-line `return` edit that only changes a scalar argument of
    `name(<literal>)` in the element of a list or set comprehension, or the
    key or value of a dict comprehension, emits no finding when neither
    version can evaluate the call. The proof requires a literal `if False`
    filter or a literal empty tuple or list iterable. It does not suppress
    changes in the iterable, a filter or a sibling expression.

36. **A method replaced from another module of the owner's import closure
    under a run-time name gets no repair card** (#19982). The closure is
    the owner module, the package `__init__.py` files above it, and the
    workspace files their imports name to any depth; a star import of a
    package follows the literal entries of its `__all__` as submodules.
    Class aliases are followed through re-exports in that closure. A file
    other than the owner module blocks the card when it writes the method
    or a dunder through the class or an alias, or when it names a writer
    (`setattr`) while binding the class or an alias. A writer word alone
    blocks nothing, so a module that writes only its own instance
    attributes and never imports the class keeps the card. The finding
    stays `weakly_exposed`; only the repair placement is withheld.
37. **A changed `except` clause names the types the edit changed.** When both
    lines are `except` clauses of plain or dotted names and name different
    types, the missing line of a `weakly_exposed` finding names the types only
    one side has and asks for a test whose input raises one (#20890). Which
    exception an input raises is not modeled, so it also says the finding may
    stay after that test. A type that both sides catch is left out, by
    Python's built-in hierarchy and older names (`KeyError` beside
    `LookupError`, `IOError` beside `OSError`); when no type is left, the line
    says that the edit may change nothing (#21981). The class does not change.

35. **A literal environment fallback depends on a known key state** (#13723).
    For a single changed string default returned by `os.environ.get`, a test
    that supplies the same key with the built-in `monkeypatch.setenv` may
    pass the same exact return assertion before and after the edit. The
    finding is `weakly_exposed` and names the absent key as the missing
    input. A test that explicitly removes the key with
    `monkeypatch.delenv(key, raising=False)` earns `exposed` when its exact
    assertion distinguishes the two returns. The read accepts a direct
    lookup or one unformatted lookup surrounded by constant f-string text.
    It requires a single related test, a literal key and values, an
    unshadowed fixture, and a direct zero-argument call to an owner that
    does nothing besides return the value. Other keys, ambient environment
    values, configured plugins, uncertain fixture registrations, rebound
    owner names and non-discriminating absent-key pins keep
    the imported-name limitation.

37. **An edit that every tested call answers alike is not credited**
    (#21137). When a one-line edit of a module-level, undecorated function
    would be `exposed`, ripr runs every call the related tests make on both
    versions. When it has read every call and each returns the same value both
    times, no assertion on a result can notice the edit. The finding is then
    `weakly_exposed`, provided some other input does tell the versions apart. So `max(n, 0)` made `max(n, 1)` is not credited by
    `assert f(5) == 5` alone, and is by `assert f(-1) == 0` beside it, in the
    same test or another. The same holds for a comparison of a computed value
    (`x + 1 > 1000` made `x + 1 >= 1000`), a condition with `and` or `or`, and a
    changed default. The message names one call with its value, and asks for a
    nearby input that returned two different values. The search varies one
    argument, by the literals of the line and the other arguments, and once more
    with a `bool` argument turned over. When ripr finds no such
    input, as for `a * b` made `b * a` or `sum(n)` made `sum(n, 0)`, the credit
    stays: the edit may change no result, and then no test could notice it.

    The function's assignments, `if` statements and expressions over numbers,
    ASCII text, lists, tuples and dicts are run, with calls of plain functions of
    its module, and of `floor`, `ceil`, `trunc`, `fabs` and `sqrt` of the
    standard module `math`. A `raise` that names its class ends a run as a return
    does (#20310): two runs end alike when they raise one class with equal
    arguments, so `if value < 0: raise ValueError("negative")` made `value <= 0`
    is not credited by `pytest.raises(ValueError, match="negative")` around
    `f(-10)`. The credit stays when any call, argument or statement is not read
    (a loop of the function, a list or dict of its module, a method, an imported
    call), when the function may be reached another way (a
    helper, a fixture, a module-level call, another function of its module), when
    a test or another module may replace a name the function reads
    (`demo.LIMIT = 3`), and when a test could tell
    equal values apart: `2` and `2.0` are one value only to `==`, and a list and
    its copy only where the test does nothing but compare. A rewrite that keeps
    a comparison on every integer (`x >= 3` made `x > 2`) follows the pinned-bound
    rule of RIPR-SPEC-0028 instead. The tests are
    `crates/ripr/src/analysis/language/python/version_run/equal_answers/tests.rs`
    and `crates/ripr/tests/python_rebound_operand_20310.rs`.

### Verdict ladder

An annotation-only variable in a function body gives no finding either
(#23256), like the module-scope one in the list below. The rule reads the
parsed file:
the changed line must open with an annotated plain name that is a statement
of a `def` body, the nearest `def` or `class` around it being that `def`,
with the same target and value on both sides. Python does not evaluate or
store that annotation. A class body keeps its finding, also inside a
function, and so do an attribute target (`self.x: int = n`), a line inside a
bracket or string, a line continued with a backslash, a local under a
`match` arm or `try`/`except*`, a line with a second statement after a `;`,
and (at module scope too) an annotation with a walrus, a `yield`, an
`await`, a call, a `lambda`, a comprehension, a comparison or an `and` or
`or`. The parts read are names, dotted names, constants, subscripts,
tuples, lists and `|`; in a function body any other binary or unary operator
between such parts is read too, since nothing applies it
(`env: dict | None = None` to `env: dict & None = None`, #21137, the
packaging `Pylock.select` instance), while at module scope that edit keeps
its finding, because the operator runs and can raise. A name the edit adds
to the annotation is not read as a use of that name. A tool
that checks local annotations while the tests run (typeguard, beartype's
import hook) is not read. The tests are
`local_annotation_only_change_in_a_function_emits_no_probe` in
`crates/ripr/src/analysis/language/python/tests.rs` and the fixtures
`python_noop_local_annotation` and
`python_local_annotation_class_in_function`.

No finding is produced for docstring, comment or blank changes, header-only
lines of a multi-line `def`, annotation-only changes (of a one-line `def`
header, or of one line directly in a multi-line header's parameter list or
its closing `) -> T:` line, #20545), a statement that only gains, drops or
retypes a `typing.cast` whose type is a string or names bound outside an
`if` (#21934; outside every function, a class body included, only a string
or a builtin type counts), a new `def` header
whose body is also added, and module-scope annotation-only variables. Then
the first matching row wins (reach / observe / discriminate):

| # | Condition | Class | R / O / D |
| --- | --- | --- | --- |
| 1 | a static limit | `static_unknown` | no / no / no with no related test; else yes (eligible) or weak (heuristic only) / same / unknown |
| 2 | no related test | `no_static_path` | no / no / no |
| 2a | no static limit, no oracle-eligible relation, and every related test replaces the owner itself via `monkeypatch`/`patch` (#13632) | `reachable_unrevealed`, never a credit | weak / no / no |
| 3 | only heuristic relations | `weakly_exposed`, no repair card | weak / weak / weak |
| 4 | strong, credited, gates pass | `exposed` | yes / yes / yes |
| 5 | strong, credited, changed default always overridden | `weakly_exposed` | yes / weak / weak |
| 6 | strong, credited, boundary or changed term (rule 20) not activated | `weakly_exposed` | yes / yes / weak |
| 7 | strong otherwise (orthogonal or error-path gate) | `weakly_exposed` | yes / weak / weak |
| 8 | weaker than strong | `weakly_exposed` | yes / weak / weak |

A changed signature default can be a fallback for an indexed lookup
(#5573). For a single return of `items[i] if i < len(items) else default`
or `next(islice(items, i, None), default)`, a strong check on an in-range
call that omits the default cannot combine with a second call that passes
an explicit fallback. To credit the change, a direct equality check must
observe a call that both omits the default and reaches the end of the
sequence. If the analyzer cannot confirm this on an otherwise credited
lookup, row 1 applies with `unsupported_syntax`. When every call provides
an explicit fallback, row 5 still applies.

A statement on the line of its header (`if n: return [1, n]`, also under
`else`, `while`, `case` and `def`) is read a second time without the header when
the edit left the header as it was. The line is `exposed` only when both
readings are (#23490).

Confidence is 0.6 for `exposed`, 0.2 for `static_unknown` and 0.4
otherwise. Python emits `reachable_unrevealed` only for row 2a, where every
related test replaces the owner itself so none runs the changed code; the
class never carries credit. Python never emits `infection_unknown`. The ladder is the existing behavior and is normative.

A `weakly_exposed` finding on one entry of a multi-line `return {` dict
(the statement opens with a bare `return {`, the entry sits at the
literal's top level, is the only entry on its line with a plain quoted key,
ends on that line, and no later entry can override it: every later
top-level entry has a distinct plain quoted key and the literal closes on a
bare `}`) carries the missing check `result["key"] == <literal>` (or
`response.json()["key"]` for a route owner; a non-literal value names
`<expected value>`). Any other shape keeps the generic missing check. This
names a check only; it never changes the class (#15357).

A `weakly_exposed` finding on a raise whose message is not on the `raise`
line names `raises E matching "<text>"` (#20586). The shapes are a wrapped
`raise E(<message>)`, and `name = <message>` directly followed by
`raise E(name)`. The text is one plain run of the message: it stops at an
interpolated value and at any character a regular expression reads specially
except `.`, has at least 8 bytes, and as a pattern (`.` matches any character)
finds no match in the message the raise had before the edit. When that old
message cannot be read, the text must come from the changed line, or that line
must only open the raise. Text over 50 bytes is cut at word ends to a part the
old message still does not match. Any other shape keeps its wording. A local that only a raise reads is
an `error_path` finding with one gap name, open or closed, so the repair its
check starts can be verified. This never changes the class.

### Decisions

The owner delegated these choices on 2026-10-04 ("make reasonable documented
decisions and proceed"). Each records the adopted option, why, and the
rejected alternative. Any can be reversed later without touching the rest.

1. **`assertNotEqual`, `!=` and `isinstance`.** Adopted: the code's
   `relational_check` / weak for all three, and RIPR-SPEC-0028 is amended.
   An inequality pins one excluded value, as RIPR-SPEC-0231 rule 1 holds
   for Rust. Rejected: 0028's exact-value reading, because it overstates.
2. **Per-test selection.** Adopted: rule 4, any strong assertion that
   observes the owner credits, and every gate holds on that same
   assertion. Rejected: keep one assertion per test with a fixed
   tie-break such as first in source order, because any single pick lets
   an unrelated assertion hide an owner assertion. Rejected: keep the
   gates as separate "any test" checks, because two assertions that each
   pass half the checks do not make one discriminator.
3. **Error-path gate.** Adopted: rule 6, an `exact_error_variant`
   assertion that itself credits. Rejected: port RIPR-SPEC-0107's Rust
   variant-token requirement, because the Python credit branches already
   need the owner name or a changed-line token in that assertion.
   Rejected in general: credit a class-only `pytest.raises(KeyError)` when the
   changed line swaps the exception class, as for `ValueError` to
   `KeyError`. Whether that discriminates depends on the class
   hierarchy: a change from `KeyError` to `LookupError` with
   `raises(LookupError)` passes on both versions, and static evidence
   does not resolve that hierarchy. Adopted for #12952: rule 6's bounded
   sibling-class proof resolves both identities and the exact changed-raise
   activation, while subtype/base and unknown-identity controls keep the
   general reading weak. Extended for #13869: the fixed builtin hierarchy is resolved
   statically for a listed set of builtins, so a swap between two disjoint
   builtins (`ValueError` to `TypeError`) reads the same way.
4. **`raises(...) as exc` with a value assertion on `exc.value`.**
   Adopted (amended 2026-10-04, #6603): rule 14 promotes the bound
   `with` item to `exact_error_variant` / strong when the test compares
   `exc.value` or `cm.exception` with `==`, like the RIPR-SPEC-0106 Rust
   upgrade. The first draft kept it uncredited because it added credit
   without proof; the corpus case `py-spec0233-ex21-exc-value` fails on
   the `KeyError("blank")` mutant, so the uncredited reading is a false
   actionable verdict. The binding proof is the rule's name and
   no-reassignment check. Rejected: any use of `exc.value`, because
   `assert exc.value is not None` pins nothing.
5. **Non-literal `match=`.** Adopted: a name bound once to a string
   literal is read as that literal (rule 2, amended after review); any
   other non-literal pattern stays strong, because it usually holds a
   real message (`re.escape(expected)`) and weakening it would turn those
   findings into false actionable verdicts. Rejected: weaken every
   non-literal pattern.
6. **`pytest.approx` and `len(x) == n`.** Adopted: unchanged,
   `exact_value` / strong; both pin a value, and the f-string gate covers
   the length case it cannot see. Rejected: weaken them. Known limit: an
   explicit `abs=` or `rel=` wide enough to accept the pre-change value
   still credits; rule 12 treats an explicit `assertAlmostEqual`
   tolerance as weak, and aligning `approx` with it is tracked in #6585
   rather than changed here without a corpus case.
7. **Unrecognized forms.** Adopted: `assertIs`, `assertIsNone`,
   `assertListEqual`, `pytest.warns`, an aliased `pt.raises` and an
   awaited mock assertion stay unrecorded (reach-only), because recording
   them adds credit no spec promises and no corpus case yet shows the
   cost. `assertAlmostEqual` was in this list until #6603: the corpus
   case `py-spec0233-ex08-almost-equal` fails on its `+ 2` mutant, so
   rule 12 records its default-tolerance form like `pytest.approx`. Rejected: add the rest here
   without evidence. Each can follow rule 12's route when a corpus case
   shows a false actionable verdict.
8. **`mocker.patch`.** Adopted: counts as `mocked_module`, because
   pytest-mock substitutes at runtime. Rejected: limit the rule to
   `unittest.mock` receivers.
9. **Callable arguments of exception assertions.** Adopted (amended
   2026-10-04, #6603): rule 13 relates the named callable as an R1
   `syntactic_call`. The first draft kept `assertRaisesRegex(E, r, f, '')`
   a reference read by R7 because no spec made a callable argument a
   call. But `unittest` and pytest document that form as calling `f`,
   and the corpus case `py-spec0233-ex20-raises-regex` fails on the
   `KeyError("blank")` mutant, so the R7 reading is a false actionable
   verdict. Rejected: relate any name passed to any call, because only
   these assertions are documented to call their argument.
10. **Non-transparent decorators.** Adopted: unchanged, `@functools.lru_cache`
    stays `decorator_indirection`, and so does `@property` by default.
    Amended (#15490): a plain builtin `@property` getter is credited, and
    its limit lifted, only by a strong exact read. The owner is a method of
    a top-level class with no bases, keywords or decorators, decorated
    exactly `@property`; its module is ASCII, spells `property` only on the
    bare `@property` decorator line, never binds or imports it (no star
    import, no `builtins`), names the class nowhere outside its body, and
    holds no attribute hook (`__getattr__`, `__getattribute__`,
    `__setattr__`, `__dict__`, `__class__`, `type`, `setattr(`,
    `delattr(`, `vars(`, a metaclass). The class body holds only methods
    and literal attributes, never names the class (`Box.total = 6` in
    `__init__`), never stores or deletes the property name
    (`self.total = 0`, `del self.total`), and binds the owner name once: a
    same-name setter, deleter or getter sibling, or any decorator naming
    the property, keeps the limit. The getter is an optional docstring and
    simple assignments followed by its one `return`, and the changed line
    is that return, with no conditional expression, `and`/`or`,
    comprehension, lambda or walrus anywhere in the getter: a branching
    getter, a changed return under an `if` or a changed line before the
    return keeps the limit. A
    related pytest test relates as `property_read` (R5a) when it reads
    `Cls(...).<name>` or `v.<name>` with `v` bound once to `Cls(...)`, `Cls`
    imported once under its own name from the owner's module; every use of
    the class is a construction, every use of a bound local is that read,
    the body is straight-line with no other call, no write, `del` or call
    of the attribute, and no patch or mock marker (`PropertyMock` among
    them). Nothing outside the test body may reach the class first: the
    test module neither rebinds the class nor writes an attribute named
    like the class, the property or any dunder, holds no namespace writer
    anywhere (`setattr`, `patch`, `sys.modules`, even in a sibling test or
    on an unrelated receiver), no autouse fixture, setup hook or
    definition-time call, no conftest fixture or hook on its directory
    chain, and no fixture substitutes the owner. The credit (`strong_oracle_observes_property_read`, `direct`)
    needs a changed `return` line of the getter (`return_value` family)
    and the test's row-selected strong assertion to be a top-level
    `assert <read> == <literal>` with no message. A bare `assert v.<name>`,
    `!=`, `is`, `in`, a chained comparison, an `or` chain, a message, an
    assertion under `if` or `with`, a relational or computed comparison, a read through a helper, a class
    access `Cls.<name>` or any doubt keeps `decorator_indirection`.
    `functools.cached_property` is unchanged. Rejected: make `@property`
    transparent, because the earlier lift alone (#8551) read a direct
    property assertion as a false actionable `weakly_exposed`.
    Amended (#15490, membership getter): when the changed line is a literal
    membership test of `self.<attr>` (rule 34), the class stores one
    `__init__` parameter in `<attr>` and no other store of `<attr>` exists in
    the class, a `property_read` test places the literal it passes for that
    parameter (positional, keyword or a literal default) on the attribute. An
    altered member that no such construction passes, with the old and new
    membership results differing, lifts the limit and reads `weakly_exposed`
    naming `self.<attr> == <member>`, whatever the assertion shape; an
    argument that is not a literal is unread and does not hit. With every
    altered member passed, or any gate failing, the verdict is the one above.
11. **`and` chains.** Adopted (2026-10-05, #6599): rule 15, the strongest
    conjunct. The first draft kept example 5's `smoke_only` reading, but
    the corpus case `py-spec0233-ex05-and-chain` fails on its mutant, so
    that reading is a false actionable verdict. Rejected: credit an `or`
    chain's strongest operand, because either side alone can pass.
12. **Effect channels.** Adopted: rule 17 with its own
    `alignment_reason`, so a consumer can tell an effect observation from
    a return-value one. Rejected: reuse `strong_oracle_observes_changed_sink_token`,
    because no changed-line token appears in the assertion. Rejected: any
    capture, file or mock read in the test, because only the channel the
    changed line writes, read through the value the test passed in,
    observes that line.
13. **Hypothesis.** Adopted: rule 19. A generated input still hides the
    boundary unless an `@example` row pins it, so a strong assertion on a
    generated parameter stays `property_based_test`; a test that asserts
    nothing is a gap, not a limit, so it keeps its actionable verdict.
    Rejected: treat every `@given` test as a limit, which hides the
    "asserts nothing" gap of `py-hypothesis-label-no-crash`.
14. **A removed term that is zero at the asserted input.** Adopted
    (2026-10-12, #6733): rule 20, evaluating one guarded-return callee one
    call deep with the boundary rule's own literal bindings. The corpus
    case `py-pytest-quote-shipping-term` removes `+ shipping_fee(...)`
    and its only test orders above the free-shipping threshold, so the
    test passes on the mutant while every gate credited `exposed`. Rejected: record
    the case as a known limit, because the false `exposed` hides a real
    gap and the shape (a fee, discount or surcharge that is zero above a
    threshold) is common in pricing code. Rejected: general
    interprocedural value evaluation, because one guarded return is the
    largest shape whose value static evidence reads without running code.
15. **A mock passed for a called parameter.** Adopted (2026-10-13,
    #7586): rule 17 reads a changed `p(...)` like `p.m(...)`, and reaches
    the mock through the owner's result when the owner returns `p`. For a
    coroutine owner the test must await that result (#14846). The
    corpus case `py-spec0233-ex09-mock-arg` fails at runtime on the
    handed 2 while ripr read it `weakly_exposed`. A rewrite that keeps the
    old argument inside it, other than literal arithmetic, does not credit
    on either form: `py-spec0233-ex09-mock-sign` wraps the argument in
    `abs`, and the test's positive input hands the mock the same value. Rejected: promote `mock_expectation` to strong
    for exact arguments, because it would credit the `abs` case too.
    Rejected: require every argument rewrite to change the value at every
    input, because a scaled argument (`amount * 100`, case
    `py-unittest-transfer-notify`) differs at every input except 0 and
    its test fails at runtime. Literal arithmetic is therefore credited,
    accepting the miss at the one input where it is the identity.
    Rejected: gate only a single wrapping call, because `max(n, 0)`,
    `n or 0` and nested wrappers return `n` unchanged just as often.
16. **A decorator argument or decorator-factory loop edit is limited by
    design.** Adopted (2026-10-26, #9619): an edit to a decorator's
    argument (`@retry(3)` to `@retry(4)`) or to the loop inside the factory
    it calls (`range(times)`) is judged by module state that persists across
    calls (`flaky()` succeeds on the third attempt), and no bounded static
    evaluator reads that soundly. The rows `py-shapes-decorator-retry-count`
    and `py-shapes-decorator-loop-bound` keep ideal `credited` and accepted
    `limited`, and stay in `missed-credit.toml` with this Decision as the
    reason. The equivalent twins `py-shapes-decorator-retry-count-slack`
    and `py-shapes-decorator-loop-bound-slack` make the same edits where
    the pinned call cannot tell (`@retry(4)`, `range(times + 1)`), so
    crediting by edit shape would read `exposed` on a test that passes on
    the mutant; they must stay `gap` or `limited`. Rejected: credit any
    test that calls a function decorated with the edited factory, because
    the twins show that call does not discriminate. Revisit with a
    fixture-backed state evaluator under its own spec, as Decision 9 of
    RIPR-SPEC-0246 does for mocha hooks.
17. **A test defined under a platform guard, or asserted inside a
    callback wrapper, is limited by design.** Adopted (2026-10-26, #9619).
    `py-trap-platform-matched` defines its test under
    `if sys.platform != "win32"`, which holds where the corpus was labeled
    and fails on Windows, where ripr also runs; a verdict that depends on
    the host would differ between machines for the same diff.
    `py-trap-wrapped-through` asserts inside a lambda handed to a local
    wrapper that re-raises, while its twin `py-trap-wrapped-swallow` hands
    the same lambda to a wrapper that swallows the failure. Telling them
    apart needs a rule that reads the wrapper's handlers, and a misread
    credits a pin the runner never sees. Both rows kept ideal `credited`
    and accepted `limited`, and stayed in `missed-credit.toml` with this
    Decision as the reason. Rule 27 (2026-10-26, #9619) later took the
    bounded wrapper rule this Decision named as its revisit, so only the
    platform-guard half stays limited by design. The twins `py-trap-platform-guarded` and
    `py-trap-wrapped-swallow` already hold the negatives: each is a
    `not_discriminated` row that must stay `gap` or `limited`. Rejected:
    credit by guard polarity, because that reads the host platform.
    Rejected: credit any lambda passed to a local helper, because the
    swallowing twin is the same shape. Revisit with a bounded wrapper rule
    (a test-file local whose every handler ends in a bare `raise`) under
    its own spec, and a platform-independent reading of the guard.

## Required Evidence

- The `specific_exception_variant_*` and `a_builtin_exception_swap_*` classifier tests in
  `crates/ripr/src/analysis/language/python/exception_variant_tests.rs` pin
  rule 6's class-only credit and refusal cases: exact context retention,
  sibling versus subtype/base identity, import/rebinding custody, builtin
  shadowing, Unicode length boundaries, prior raises/returns, explicit
  module/framework admission and the sole type-only replacement requirement.
- `crates/ripr/src/app/tests/python_exception_variant.rs::check_output_python_exception_variant_preserves_import_environment_guards`
  drives the real workspace check through cold and warm file facts, Unicode
  activation and import-configuration refusal/restoration. A flat-layout
  package with `pythonpath = ["."]` supplies the runnable positive case;
  `pythonpath = ["src"]` remains a refusal control for that flat owner.
- `check_output_python_exception_variant_admits_scanned_src_imports` in the
  same module admits the canonical src layout with cold and warm facts and
  refuses competing/aliased configurations, framework shadows under `src`,
  active initializers and mixed class/function module spellings.
- `check_output_python_import_identity_checks_excluded_module_sources`
  checks direct `core` and full `src.core` imports against excluded source
  shadows at the same canonical gap, with removal restoring credit.
  `check_output_python_import_identity_rejects_non_module_paths` refuses
  dotted physical file/directory names and a workspace `sys` shadow.
- The same app test module's
  `check_output_python_exception_variant_rejects_framework_shadows` checks
  source modules/packages and compiled module/package presence at known
  import roots. Adding each shadow removes credit at the same canonical gap;
  deleting it restores the credit through the real workspace check.
- `fixtures/python_exception_framework_shadow_no_credit` and
  `fixtures/evidence-promotion-honesty-corpus/cases/12952-python-exception-framework-shadow.json`
  pin the known-wrong promotion: a local `pytest.py` context that accepts
  both exception variants remains `weakly_exposed` / `broad_error` / weak.
  The independent RIPR-SPEC-0108 invariant rejects re-blessing it as exposed.
- `fixtures/python_exception_dotted_module_no_credit` and its corresponding
  RIPR-SPEC-0108 corpus fragment retain the weak finding when a physical
  filename containing a dot cannot supply the claimed package import.
  The independent import check fails on both source versions.
- Each Problem row reads the class the rules give, through
  `classify_change_with_old` and in `ripr check --json` for a fixture.
- Swapping two assertions in a test, or two test names, never changes a
  class on the acceptance set.
- Every "unchanged" example keeps its kind, strength, relation and class.
- Golden drift lists every Python finding whose class, relation or
  `oracle_alignment` moved, split into credit gained (rules 4, 6, 8, 12,
  13, 14, 15, 16, 17, 19) and
  credit removed (rules 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 13, 18, 19, 20).
- The static-limit detectors have a negative test per token rule (a
  string literal, a longer identifier, a `.` receiver).

## Non-Goals

- No new oracle kind, strength, relation, limit kind or alignment value,
  apart from rule 17's `alignment_reason` token.
- No helper body resolution, fixture resolution or import graph. Rule
  20 reads one owner-module callee of a single guarded-return shape; it
  is not a general value evaluator.
- No change to the boundary activation rule, apart from rule 16's offset
  operands, and no change to the changed-default rule, the dunder rules
  or RIPR-SPEC-0201.
- No relation for a callable passed to any call other than the
  exception assertions of rule 13.
- No change to Rust, TypeScript or Perl classification.
- No claim about runtime mutation outcomes.

## Acceptance Examples

Unless stated, the owner is `src/subject.py`
`def parse(text): return int(text) + 1` (changed from `return int(text)`),
and the test is `tests/test_subject.py`, which imports each owner from
`src.subject` (`from src.subject import parse`). The error owner `perr` is
`def perr(text):` / `if not text:` / `raise KeyError('empty')` /
`return int(text)`, with the raise line changed from
`raise ValueError('empty')`, imported the same way.

1. `assert parse('1') == 2`: `exact_value` / strong, `syntactic_call`,
   `exposed`, `direct` (unchanged).
2. `assert parse('1') != 0`: `relational_check` / weak, `weakly_exposed`
   (unchanged).
3. `self.assertNotEqual(parse('1'), 2)` in a `unittest.TestCase`:
   `relational_check` / weak, `weakly_exposed` (unchanged; 0028 amended).
4. `assert isinstance(parse('1'), int)`: `relational_check` / weak
   (unchanged).
5. `assert parse('1') == 2 and other == 3`: `exact_value` / strong,
   `exposed`, `direct` (today `smoke_only` / smoke, `weakly_exposed`;
   rule 15). `assert parse('1') == 2 or other == 3`: `smoke_only` /
   smoke, `weakly_exposed` (unchanged). `assert int('1') == 1 < parse('1')`:
   `relational_check` / weak, `weakly_exposed` (today `exact_value` /
   strong, `exposed`, inferred; rule 1).
6. `self.assertEqual(1 + 1, 2, parse('x'))`: `weakly_exposed` (today
   `exposed`, inferred; rule 4: the owner call is the failure message).
   `assert 1 + 1 == 2, parse('x')`: the same.
   `assert parse('1') == parse('1')`: `relational_check` / weak,
   `weakly_exposed` (today `exact_value` / strong, `exposed`). The same for
   `self.assertEqual(parse('1'), parse('1'))`.
   `self.assertEqual(first=parse('1'), second=2)`: `exact_value` /
   strong, `exposed` (unchanged; named operands are compared). `assert norm('a b') ==
   norm('ab')` is not a tautology: whitespace inside a string literal is
   part of the value, so it keeps `exact_value` / strong.
7. `assert parse('1') == pytest.approx(2.0)`: `exact_value` / strong,
   `exposed` (unchanged).
8. `self.assertAlmostEqual(parse('1'), 2.0)` only: `exact_value` /
   strong, `exposed` (today no assertion, reported `unknown`,
   `weakly_exposed`; rule 12, #6603). With `delta=100` or `places=0`:
   `relational_check` / weak, `weakly_exposed` (class unchanged). With
   `places=None`: as the default form. `checks.assertAlmostEqual(parse('1'),
   2.0)` only, through a project helper: no assertion, `weakly_exposed`
   (unchanged).
9. `m = parse('1')` then `m.assert_called_once_with(1)`:
   `mock_expectation` / medium, `weakly_exposed` (unchanged). For an
   owner `def on_parse(text, handler): handler(int(text) + 1)` then
   `return handler`, changed from `handler(int(text))`, the test
   `m = on_parse('1', Mock())` / `m.assert_called_once_with(1)`:
   `exposed` (today `weakly_exposed`; rule 17, #7586), since `m` is the
   mock the test passed. With the change `handler(abs(int(text)))`
   instead: `weakly_exposed` (unchanged), since `abs` hands the mock 1 at
   that input.
10. `np.testing.assert_array_equal(parse('1'), [2])` only, with
    `import numpy as np` in the test file: `exact_value` / strong,
    `exposed` (today `unknown` helper, `static_unknown`,
    `opaque_custom_assertion_helper`; rule 28, #10936). Without that import,
    or with `np` bound by anything else: `unknown` helper, `static_unknown`,
    `opaque_custom_assertion_helper` (unchanged). `assertpy`'s
    `assert_that(parse('1')).is_equal_to(2)` with `from assertpy import
    assert_that` reads the same way.
11. `assert_that(parse('1')).is_equal_to(2)` only, where `assert_that` is
    a project helper (`from tests.fluent import assert_that`): `unknown`
    helper, `static_unknown`, `opaque_custom_assertion_helper` (today no
    assertion, `weakly_exposed`; rule 3).
12. `assert parse('1') == 2` then `assert other == 3`: `exposed`,
    `direct`, reported oracle `assert parse('1') == 2` (today
    `weakly_exposed`, `orthogonal`).
13. `assert other == 3` then `assert parse('1') == 2`: `exposed`,
    `direct` (unchanged).
14. Error owner, `with pytest.raises(KeyError, match='empty'): perr('')`:
    `exact_error_variant` / strong, `exposed`, `direct` through the owner
    identity token `perr` (the first successful credit branch, before
    `changed_sink_token`; the exposure classification remains `exposed`).
    This example exercises owner-identity credit, not changed-sink-token
    credit; the exception class changes as specified above.
15. Error owner, `with pytest.raises(KeyError): perr('')`: `broad_error` /
    weak, `weakly_exposed` (unchanged).
16. Error owner, `assert perr('1') == 1` only: `weakly_exposed`
    (unchanged).
17. Error owner, the `raises(KeyError, match='empty')` block then
    `assert perr('1') == 1` in one test: `exposed` (today
    `weakly_exposed`).
18. Error owner, `test_a` holds the `raises(..., match='empty')` block and
    `test_b` holds `assert perr('1') == 1`: `exposed` (today
    `weakly_exposed`). With the bodies swapped between the names:
    `exposed` (unchanged).
19. Error owner, `with pytest.raises(KeyError, match='.*'): perr('')`:
    `broad_error` / weak, `weakly_exposed` (today `exact_error_variant` /
    strong, `exposed`). With `pytest.raises(Exception, match='')`:
    `broad_error` / weak, `weakly_exposed` (class unchanged). With
    `match='empty|blank'` and the raise line changed only in its
    message, from `'empty'` to `'blank'`: `broad_error` / weak,
    `weakly_exposed` (today `exact_error_variant` / strong, `exposed`,
    inferred; rule 2). With `pattern = '.*'` in the test body and
    `match=pattern`, and the same message-only change: `broad_error` /
    weak, `weakly_exposed` (today `exact_error_variant` / strong; class
    unchanged, since neither `perr` nor `blank` is in the item; rule 2).
20. Error owner, `self.assertRaisesRegex(KeyError, 'empty', perr, '')` in
    a `unittest.TestCase`: relation `syntactic_call`,
    `exact_error_variant` / strong, `exposed` (today `same_stem`, oracle
    not used, `weakly_exposed` with no repair card; rule 13, #6603).
    `self.assertRaises(KeyError, perr, '')`: `syntactic_call`,
    `broad_error` / weak, `weakly_exposed` (today `same_stem`, no repair
    card). The same call with
    `lambda: perr('')` in place of `perr, ''`: unchanged from today.
21. Error owner, `with pytest.raises(KeyError) as exc: perr('')` then
    `assert str(exc.value) == "'empty'"`: `exact_error_variant` / strong,
    `exposed` (today `weakly_exposed`; rule 14, #6603). The same with
    `with self.assertRaises(KeyError) as cm:` and
    `self.assertEqual(str(cm.exception), "'empty'")`: `exposed` (today
    `weakly_exposed`). With the raise line changed only in its message,
    `raise KeyError('blank')` from `raise KeyError('empty')`, and the
    same pytest test: `exposed` through the owner call in the `with`
    body (today `weakly_exposed`; the corpus case
    `py-spec0233-ex21-exc-value` has this shape).
22. Owner `def build(): return {'port': 80, 'timeout': 8080}`, changed
    from `'port': 8080`; test `assert build()['timeout'] == 8080`:
    `weakly_exposed`, `orthogonal` (today `exposed`). Test
    `assert build() == {'port': 80, 'timeout': 8080}`: `exposed`
    (unchanged). Owner `def build(): return {'port': 80, 'timeout': 80}`,
    changed from `'port': 8080`; test `assert build()['timeout'] == 80`:
    `weakly_exposed`, `orthogonal` (today `exposed`, because the `80`
    literal matches the changed value whatever key holds it).
23. Owner `def build(): return [80, 8080]`, changed from `[8080, 8080]`;
    test `assert build()[1] == 8080`: `weakly_exposed` (today `exposed`).
24. Owner `class Cart:` / `def total(self): return 5 + 1`, changed from
    `return 5`. Test `from src.subject import Cart` and
    `assert other.total() == Cart.LIMIT`: `weakly_exposed`, `orthogonal`
    (today `exposed`). Test `c = Cart()` then `assert c.total() == 6`:
    `exposed`, bound receiver (unchanged). Test with no import,
    `other = Other()` then `assert other.total() == 6`: `syntactic_call`,
    `weakly_exposed` (unchanged).
25. `src/other.py` also defines `parse`; test
    `from src.other import parse` and `assert parse('1') == 2`: not
    related, `no_static_path` (today `syntactic_call`, `weakly_exposed`,
    measured without `src/other.py`).
    A test with no import of `parse` and the same assertion:
    `syntactic_call`, `weakly_exposed` (unchanged).
26. Owner `def label(x): return content_type(x)`, changed from
    `content_kind(x)`; test `assert label(1) == 'a'`: no static limit,
    `exposed` (today `static_unknown`, `metaprogramming`). Changed to
    `return type(x)`: `metaprogramming` (unchanged). Changed to
    `return x.type(1)`: no static limit.
27. Owner module has `import os`; changed `return pos.x + 1` in
    `def shift(pos)`, test `assert shift(p) == 3`: no static limit (today
    `missing_import_graph`). Changed `return os.getcwd()`:
    `missing_import_graph` (unchanged).
28. Changed `return 'lambda x'` in `def label(x)`: no static limit (today
    `unsupported_syntax`). Changed
    `return sorted(x, key=lambda v: -v)`: `unsupported_syntax`
    (unchanged). Changed `return my_getattr(x)`: no static limit (today
    `dynamic_dispatch`); `return getattr(x, 'a')`: `dynamic_dispatch`
    (unchanged).
29. Related test with `client.patch('/x')` and `assert parse('1') == 2`:
    no static limit, `exposed` (today `static_unknown`, `mocked_module`).
    `from unittest.mock import patch` and `with patch('os.getcwd'):`, or
    `mocker.patch('os.getcwd')`: `static_unknown`, `mocked_module`
    (unchanged).
30. Owner `@property def v(self)` in `class C`, changed body line:
    `static_unknown`, `decorator_indirection` (unchanged). Decision 10's
    one exception: in a plain `class C` whose getter is a single changed
    `return`, a related test `assert C().v == 1` in a test module with no
    namespace writer, autouse fixture or setup hook reads `exposed`,
    `strong_oracle_observes_property_read` (#15490). The corpus case
    `py-spec0233-ex30-property` keeps the limit: a sibling test in its
    module calls `client.patch(...)`, a namespace writer.
31. Owner `def fmt(n): return f"NO:{n}"`, changed from `f"ID:{n}"`.
    `test_a` asserts `assert len(fmt(7)) == 4`; `test_b` calls `fmt(7)` and
    asserts `assert other == "x"`: `weakly_exposed`, `orthogonal` (today
    `exposed`, inferred). A test asserting `assert fmt(7) == "NO:7"`:
    `exposed` (unchanged).
32. Owner `def build(): return {'port': 80, 'timeout': 8080}`, changed
    from `'port': 8080`. `test_a` asserts
    `assert build()['timeout'] == 1`; `test_b` calls `build()` and asserts
    `assert expected == {'port': 1}`: `weakly_exposed`, `orthogonal`
    (today `exposed`, inferred: identity from `test_a`, whole-collection
    gate from `test_b`).
33. Changed `return sorted(x, key=lambda: 0)`: `unsupported_syntax`
    (today no limit). Changed `return getattr (x, 'a')`:
    `dynamic_dispatch` (today no limit).
34. Error owner, `with pytest.raises(KeyError) as exc: perr('')` then
    `assert exc.value is not None`: `weakly_exposed` (class unchanged;
    rule 14 needs `==`). The reported kind is `broad_error` / weak under
    rule 4 (today `relational_check`, the last weak assertion). With
    `exc = other` between the block and
    `assert str(exc.value) == "'empty'"`: `weakly_exposed` (unchanged;
    `exc` was assigned again). The same with `exc.value.args = ('empty',)`
    in place of `exc = other`: `weakly_exposed` (unchanged). With
    `assert str(exc.value) == "'empty'"` inside the `with` body after
    `perr('')`: `weakly_exposed` (unchanged; the comparison never runs
    when the call raises). With `assert len(str(exc.value)) == 7` after
    the block: `weakly_exposed` (unchanged; a length read does not pin
    the message, and `'empty'` and `'blank'` have equal length).
    With an owner `def perr(text, **kwargs):` (same body),
    `pytest.raises(KeyError, perr, '', match='empty')`, the callable
    form: `syntactic_call`, `broad_error` / weak, `weakly_exposed`
    (rule 13; `match=` goes to `perr`; today `same_stem`, class
    unchanged). With `def handle(x):` whose `except ValueError:` line is
    changed to `except:`, and only `assert handle(1) == 1`: error-path
    family, `weakly_exposed` (today `exposed`, inferred; rule 5).
35. Module `LIMIT = 5000` and `def fee(s):` / `if s > LIMIT - 1:` /
    `return 0` / `return 499`, the `if` line changed from `s >= LIMIT`;
    test `assert fee(4999) == 499`: `exposed` (today `weakly_exposed`;
    rule 16). Test `assert fee(6000) == 0` only: `weakly_exposed`
    (unchanged; the boundary is not activated).
36. Owner `def show(n): print(n * 2)`, changed from `print(n * 3)`;
    test `def test_s(capsys):` / `show(2)` /
    `assert capsys.readouterr().out == '4\n'`: `exposed`, `direct`,
    `strong_oracle_observes_changed_effect_channel` (today
    `weakly_exposed`, `orthogonal`; rule 17). The same test with
    `captured = capsys.readouterr()` taken before `show(2)` and
    `assert captured.out == ''`: `weakly_exposed`. Test
    `assert show(2) is None` only: `weakly_exposed` (unchanged). For a
    method owner `Printer.show` with the same body, a test calling
    `Fake().show(4)` on another class: `weakly_exposed`.
37. Owner `def notify(c, u): c.send(u, 'welcome')`, changed from
    `'hi'`; test `c = Mock()` / `notify(c, 'u')` /
    `c.send.assert_called_once_with('u', 'welcome')`: `exposed` (today
    `weakly_exposed`; rule 17). With `c.send.assert_called_once()`,
    `c.send.assert_called_once_with('u', ANY)`,
    `c.send.assert_called_with('u', 'welcome')` or
    `c.send.assert_any_call('u', 'welcome')`: `weakly_exposed`
    (unchanged). With `def notify(c, a, u):` whose unchanged line calls
    `a.send(u)`, the assertion `a.send.assert_called_once_with('u')`:
    `weakly_exposed` (`a` is not the changed collaborator). Owner
    `def save(p, t): p.write_text(t.lower())` and a test that passes `f`
    and asserts `f.read_text() == 'a'`: `exposed` (rule 17). Owner method
    `def bump(self): self.count = self.count + 2` and a test
    `c = Counter()` / `c.bump()` / `assert c.count == 2`: `exposed`
    (rule 17); with `assert c.count > 0`: `weakly_exposed` (unchanged).
38. Owner `def tax(x): return x * 8 // 100`, changed from `x * 7 // 100`,
    and `def checkout(x): return x + tax(x)` in the same module; test
    `assert checkout(1000) == 1000 + tax(1000)`: `weakly_exposed` (today
    `exposed`; rule 18). Test `assert tax(1000) + 1 == 81`: `exposed`
    (unchanged).
39. Owner `def passed(score): return score >= 50`, changed from
    `score > 50`. Test `@given(st.integers(0, 100))` / `@example(49)` /
    `@example(50)` / `def test_p(score):` /
    `assert passed(score) == (score >= 50)`: `exposed` (today
    `static_unknown`, `property_based_test`; rule 19). Without the
    `@example` rows: `static_unknown`, `property_based_test`
    (unchanged). A `@given` test `def test_p(tmp_path, score):` that only
    calls `passed(score)`: `score` is not a fixture, and the finding is
    `weakly_exposed` (today `static_unknown`,
    `unresolved_pytest_fixture`; rule 19).
40. Module `FREE = 5000`, `def ship(s):` / `if s >= FREE:` / `return 0`
    / `return 499`, and `def quote(s): return {'total': s}`, changed from
    `return {'total': s + ship(s)}`; test
    `assert quote(6000)['total'] == 6000` only: `weakly_exposed`, missing
    discriminator `ship(s) != 0` (today `exposed`; rule 20, #6733). Adding
    `assert quote(1000)['total'] == 1499`: `exposed` (unchanged; that call
    activates the term). With `amount = 6000` and `quote(amount)`:
    `exposed` (unchanged; the input does not resolve). With `ship` changed
    to `return s // 100`: `exposed` (unchanged; not a guarded return).

41. Class `Account` with `def deposit(self, amount): self.balance += amount`,
    changed to `self.balance = self.balance + amount`; conftest
    `@pytest.fixture` / `def account(): return Account(100)` with
    `from shop import Account`; test `def test_d(account):` /
    `account.deposit(50)` / `assert account.balance == 150`: the same
    verdict as `account = Account(100)` inlined in the test body (today
    `static_unknown`, `unresolved_pytest_fixture`; L8,
    `py-fixtures-deposit`). An argument may also be a list, tuple, set or
    dict display built only from literals (`Cart([3, 4])`,
    `Account(balance=[100])`): a display names no variable and calls
    nothing, so the fixture still builds the value the inlined construction
    would. A display that names a variable, calls something, stars an
    element or is a comprehension is a non-literal argument. A `yield`, an
    extra statement, a fixture
    parameter, decorator arguments, a second decorator, an `async def`, a
    non-literal or starred argument, another class, a class from another
    module, a renamed import, a second binding of the class or the
    fixture name, a star import, `pytest_plugins`, another fixture or hook
    (here or up the chain) that names `account`, a nearer conftest that
    imports or assigns `account` or overrides it with `name="account"`,
    `pytestmark`, a `pytest_*` hook, a fixture that walks
    `request.fixturenames`, an imported fixture name, a defaulted
    parameter, a test decorator, a test that rebinds it, a test module
    that binds it and a class-level test all keep `static_unknown`,
    `unresolved_pytest_fixture` (unchanged).

42. Function `def handling_fee(amount): return 0 if amount >= 100 else 5`,
    changed to `amount > 99`; conftest
    `@pytest.fixture(params=[(99, 5), (100, 0)], ids=["below", "at"])` /
    `def fee_case(request): return request.param`; test
    `def test_fee(fee_case):` / `amount, fee = fee_case` /
    `assert handling_fee(amount) == fee`: the same verdict as
    `@pytest.mark.parametrize("amount, fee", [(99, 5), (100, 0)])` over
    `assert handling_fee(amount) == fee` (`exposed`; today
    `static_unknown`, `unresolved_pytest_fixture`; L8,
    `py-fixtures-fee-boundary`). Rows `(50, 5), (200, 0)` read
    `weakly_exposed`, as the decorated form does. Named, list,
    `pytest.param`, starred or non-literal rows, empty params, callable
    or short `ids=`, `scope=`, `autouse=`, a positional decorator argument, a
    transformed `request.param`, an extra fixture statement or parameter,
    a second decorator or definition; an unpack of the wrong arity, a
    starred, nested, attribute, chained or subscripted unpack, an unpack
    that is not first, a later rebinding or read of the fixture, a nested
    scope, a duplicate name, a defaulted or shadowing parameter, a foreign
    test decorator; a dependent fixture, a request walk,
    `pytest_generate_tests`, a star import, a module import of the name and
    a nearer conftest binding all keep `static_unknown`,
    `unresolved_pytest_fixture`. A test that also carries its own
    parametrize mark keeps only the mark's cases, and the fixture stays
    unresolved: `static_unknown`, `unresolved_pytest_fixture` (today
    `exposed`, a false credit for off-boundary rows).

43. Owner `def f(x): return x * 3`, changed from `x * 2`: tests
    `self.assertEqual(f(2) > 0, True)`, `assert f(3) % 3 == 0` and
    `assert len(str(f(3))) == 1` are each `weakly_exposed` (today `exposed`;
    `py-coarse-sign`, `py-coarse-residue`, `py-coarse-text-length`), and
    `assert f(3) == 6` stays `exposed` (`py-coarse-exact-control`).

- example `package-init-ancestor`: `shapes/rates/table.py` changes
  `RATE_TABLE = {"gold": 10, "silver": 5}` to gold 11. The ancestor
  `shapes/__init__.py` loads the real table, then rebinds `rates` to an
  alternate package whose `table.lookup` returns 10 independently. A test
  imports `shapes.rates.table as t` and asserts `t.lookup("gold") == 10`:
  no credit for the real table; the runtime mutant passes.
- example `package-init-reexport`: The same table edit with
  `shapes/rates/__init__.py` containing `from . import table` and an empty
  ancestor initializer: the same exact assertion credits the real table;
  the runtime mutant fails that assertion.
- example `package-init-shadow`: The same table edit with the immediate
  package initializer loading `table`, then binding `from . import alternate
  as table`, where `alternate.lookup` returns 10 independently: the same
  exact assertion gives no credit for the real table; the runtime mutant
  passes. Import and test execution succeed in both negative cases.

## Test Mapping

- Existing: `crates/ripr/src/analysis/language/python/doctest_gate_tests.rs`
  `an_example_the_edit_breaks_is_a_test`,
  `an_example_both_functions_satisfy_is_not_a_test`,
  `doctests_not_collected_yield_nothing`,
  `an_example_added_by_the_diff_is_not_its_own_oracle`,
  `a_doctest_directive_or_continuation_drops_the_docstring`,
  `a_function_the_evaluator_cannot_run_is_not_read`,
  `a_decorated_function_is_not_read`, `a_rebound_name_is_not_read`,
  `a_test_dictionary_replaces_the_docstring_examples`,
  `a_conftest_that_ignores_collection_stops_the_read`,
  `conftest_hooks_and_namespaces_outside_the_file_path_stop_the_read`,
  `newer_pytest_config_files_leave_collection_unknown`,
  `attached_short_flags_and_cache_selectors_stop_the_read`,
  `a_positional_collection_target_in_addopts_stops_the_read`,
  `a_module_that_binds_len_is_not_read`,
  `an_escape_in_the_docstring_source_drops_it`,
  `a_trailing_comment_on_the_example_line_does_not_hide_the_comparison`.
- Existing: `crates/ripr/src/analysis/language/python/helper_assertions_tests.rs`
  `given_a_reraising_wrapper_when_it_runs_a_helper_lambda_then_the_helper_call_is_the_assertion`,
  `given_a_wrapper_that_can_swallow_when_it_runs_a_helper_lambda_then_nothing_resolves`,
  `given_a_reraising_wrapper_when_the_call_is_not_a_bare_helper_lambda_then_nothing_resolves`,
  `given_a_wrapper_name_the_test_rebinds_or_imports_when_called_then_nothing_resolves`,
  `given_a_reraising_wrapper_around_an_unresolvable_helper_when_called_then_nothing_resolves`.
- Existing: `crates/ripr/src/analysis/language/python/swallowing_wrapper_tests.rs`
  (rule 27, amended)
  `given_a_swallowing_wrapper_around_an_assert_only_helper_then_no_assertion_can_fail`,
  `given_a_wrapper_that_lets_the_assertion_escape_then_admission_stays_unresolved`,
  `given_a_helper_that_can_escape_an_exception_handler_then_admission_stays_unresolved`,
  `given_a_rebound_or_unproven_name_then_the_swallowing_read_is_refused`,
  `given_a_swallowed_helper_beside_a_real_assertion_then_the_assertion_is_recognized`.
- Existing: corpus rows `py-trap-wrapped-swallow`, `py-trap-wrapped-partial`,
  `py-trap-wrapped-conditional` and `py-trap-wrapped-finally` (`cargo xtask
  verdict-corpus check --language python`): rule 27's runtime-verified
  swallowing negatives, which must never credit.
- Existing: corpus rows `py-trap-platform-guarded` and
  `py-trap-wrapped-swallow` (`cargo xtask verdict-corpus check --language
  python`): Decision 17's negatives, which must never credit.
- Existing: corpus rows `py-shapes-decorator-retry-count-slack` and
  `py-shapes-decorator-loop-bound-slack` (`cargo xtask verdict-corpus
  check --language python`): Decision 16's negatives, which must never
  read `exposed`.
- Existing: `crates/ripr/src/analysis/language/python/doctest_eval/tests.rs`
  `floor_division_and_modulo_follow_the_divisor_sign`,
  `slices_normalize_indexes_like_python`,
  `integer_overflow_and_bool_int_confusion_decide_nothing`,
  `an_exponential_replace_chain_is_refused_not_built`,
  `a_deep_sum_is_refused_not_recursed`.
- Existing: `crates/ripr/src/analysis/language/python/python_tests.rs`
  `oracle_for_call_recognizes_all_unittest_and_mock_variants`,
  `oracle_for_call_recognizes_async_mock_expectations`,
  `collect_with_item_assertions_treats_pytest_raises_match_as_exact_error`,
  `contains_dynamic_dispatch_detects_registry_indexed_call`,
  `contains_metaprogramming_detects_metaclass_declarations`,
  `test_has_mocked_module_recognizes_dotted_patch_decorator`.
- Existing: `crates/ripr/src/analysis/language/python/tests.rs`
  `error_path_change_with_value_oracle_not_exposed`,
  `error_path_change_with_exception_oracle_stays_exposed`,
  `dict_changed_element_sibling_key_oracle_not_exposed`,
  `dict_changed_element_whole_comparison_stays_exposed`,
  `list_changed_element_sibling_index_oracle_not_exposed`,
  `fstring_length_invariant_change_via_len_aggregate_not_exposed`,
  `method_name_class_constructed_but_method_on_other_receiver_does_not_credit_exposed`,
  `src_layout_same_named_function_from_other_module_does_not_credit_exposed`,
  `static_limit_detection_covers_python_preview_limit_kinds`,
  `classify_change_opaque_custom_assertion_helper_fails_closed`.
- Rules 15 to 19:
  `crates/ripr/src/analysis/language/python/verdict_corpus_tests.rs`
  pins a crediting and a non-crediting form of each (examples 5, 35 to
  39, and rules 1, 2, 4 and 9 alongside them);
  `python/hypothesis.rs` unit tests pin `@given` pairing and `@example`
  rows.
- Corpus (#6597): `py-spec0233-ex05-and-chain` (rule 15; the
  `py-conjuncts-*` cases add an exact owner conjunct credited, an exact
  conjunct on a constant, all-weak conjuncts, an `or` chain and a `not`
  comparison scored as gaps),
  `py-pytest-shipping-threshold` and `py-unittest-fee-waiver-mixin`
  (rule 16; the `py-offsets-*` cases add a `C - 1` and a `C + 1` operand
  hit at the boundary value credited, a parametrize row at `threshold - 1`
  credited, and inputs that miss the boundary value scored as gaps),
  `py-fixtures-report-file`, `py-unittest-transfer-notify` and
  `py-unittest-deposit-add` (rule 17; the `py-channels-*` cases add exact `capfd` and
  local-after-owner `readouterr()` output, a file read back through the
  written parameter, and an arithmetic-wrapped mock argument credited, and a
  `capsys` read before the owner, stderr read as stdout, the other
  parameter's file, `assert_called_with`, `assert_any_call`, an argument-free
  or `ANY` mock assertion and an `abs(n)` rewrite scored as gaps), `py-pytest-tax-self-computed`
  (rule 18), and `py-hypothesis-passing-threshold` and
  `py-hypothesis-label-no-crash` (rule 19).
- Planned: one `classify_change_with_old` test per acceptance example,
  and an order-swap test that runs examples 12, 13, 17 and 18 in both
  orders.
- Planned: a split-gate test for examples 31 and 32.
- Planned: a negative detector test per token case of rule 8.
- Rules 3, 12 to 14 and 20: `verdict_corpus_tests.rs` pins examples 8,
  11, 20, 21, 34 and 40 with crediting and non-crediting forms: the
  explicit-tolerance, non-`self` receiver and `assertNotAlmostEqual`
  negatives; the `assertRaises` callable, a trivial regex and another
  function as the callable; the message-only change of example 21, whose
  comparison holds the old message; the `cm.exception`, `repr(...)` and
  `assertRaisesRegex ... as cm` forms; and the reassigned-`exc`, tuple
  target, walrus, `setattr`, attribute assignment, wrong-field,
  inside-the-body, length-read, `is not None`, both-operands-read and
  tautology negatives. The callable form's boundary binding has an
  activated and an unactivated pin. Rule 20 pins cover a rebound
  parameter, an unbindable strong call, a patched and a redefined
  callee, a subtracted term whose zero comes from the fallback branch,
  and the discriminator and observed values of example 40.
  `term_activation.rs` unit tests pin the term reader, including the
  precedence, open-bracket, continuation, string, comment, default
  value, unary-sign and changed-argument negatives, and integer zero.
- Corpus: `py-spec0233-ex08-almost-equal`,
  `py-spec0233-ex20-raises-regex` and `py-spec0233-ex21-exc-value`
  (#6597) score credited under rules 12 to 14; the `py-almost-*` cases
  cover rule 12's other forms (default and `places=None` credited,
  explicit `places=` and `delta=`, the positional `delta`, a spread and a
  non-`self` receiver scored as a gap), the `py-raises-*` cases cover
  rules 13 and 14 (a callable-form `raises` or `assertRaises`, with and
  without `match=`, and a coarse length read of a bound exception score
  as gaps; a bound `.exception` compared with `==` and an `.args` index
  score credited),
  `py-spec0233-ex11-fluent-helper` scores limited under rule 3, and
  `py-pytest-quote-shipping-term` scores its ideal `weakly_exposed` under
  rule 20. Example 34's `exc.value is not None` and length forms have
  cases (`py-spec0233-ex34-exc-not-none`, `py-spec0233-ex34-exc-length`,
  #7546); `assertRaises` callable and `assertRaises ... as cm` now have
  cases (`py-raises-callable-unittest`,
  `py-raises-bound-unittest-exception`), and any other example 34 form
  needs its own case before that part reads as established.
  Example 9 has an argument case (`py-spec0233-ex09-mock-arg`) whose
  mutant the `assert_called_once_with` expectation kills, which scores
  credited under rule 17's called-parameter form, and a sign case
  (`py-spec0233-ex09-mock-sign`) the test cannot see, which stays at its
  ideal gap under the wrapped-argument gate.
- Rule 17's called-parameter form (#7586): `verdict_corpus_tests.rs` pins
  the returned and the passed-local mock, the `abs` wrap, an owner that
  returns another value, rebinds the parameter or has a second `return`,
  and the argument-free and last-call-only expectations. A second test
  pins the gate on `p.m(...)`: nested and multi-argument wrappers, `or`,
  parentheses, an attribute read, an equal numeric literal and an old line
  with a comment or an assignment, a starred argument, identity
  arithmetic and a requoted string or respelled number do not credit;
  literal arithmetic on either side, an added argument, a changed keyword
  set, different literals and another name do. Each row pins the
  arguments the new call passes (#7719). A third test pins a
  `@classmethod` and a `@staticmethod` owner called on its imported class,
  through the returned and the passed-local mock, an import alias, a
  staticmethod handler in second position and a classmethod receiver
  named `klass`. It keeps uncredited the result of a classmethod with a
  second decorator, an instance method called on the class, a decorator
  that only ends in `classmethod`, a same-named method of another class
  and a class name the test rebinds (#7634).

- L8's literal owner-instance fixture (#9619):
  `crates/ripr/src/analysis/language/python/literal_fixture_tests.rs`
  pins the inlined control, the conftest and same-module fixture, and
  every negative shape and interference route of example 41.
  `crates/ripr/src/analysis/language/python/class_identity_tests.rs` pins
  the re-exported class, the standard-library and fixture-free scope
  imports, and the imports that keep the limit (#15967).
- Async test styles (#14803):
  `crates/ripr/src/app/tests/python_test_style_matrix.rs` pins the
  `pytest_asyncio` literal fixture, the awaited result local, the
  `IsolatedAsyncioTestCase` and `asyncSetUp` rows (weak, strong before and
  strong after the diff) and their negatives: a plain `pytest.fixture`
  coroutine, an alias that becomes `pytest_asyncio`'s only after the def,
  and `asyncSetUp` on a plain `TestCase`.
- L8's literal-params fixture and the parametrize-mark scope (#9619):
  `crates/ripr/src/analysis/language/python/param_fixture_tests.rs` pins
  the decorated control, the conftest, same-module and single-name forms,
  the off-boundary parity and every negative shape of example 42;
  `classify/tests.rs` `an_indirect_parametrize_argname_is_an_unresolved_fixture`.
- Rule 21's `approx` band shapes (#13723):
  `crates/ripr/src/analysis/language/python/approx_band_tests.rs` pins the
  positional band (`a_positional_band_is_read_in_pytests_parameter_order`,
  `a_positional_band_outside_the_read_shape_keeps_abstaining`), pytest's own
  `approx` (`only_pytests_own_approx_band_is_read`), the named band constant
  (`a_band_named_by_test_module_constants_is_read`,
  `a_named_band_that_may_differ_at_the_assertion_keeps_abstaining`), the
  memoized owner (`functools_memoization_returns_the_decorated_result`,
  `a_decorator_that_may_change_the_result_keeps_abstaining`), the longer
  body (`a_straight_line_body_is_rebuilt_when_the_line_is_the_whole_diff`,
  `a_body_that_cannot_be_rebuilt_keeps_abstaining`), the method owner
  (`a_method_called_on_a_fresh_plain_instance_is_read`,
  `a_method_whose_instance_may_differ_keeps_abstaining`), a replaced cache
  decorator or class dunder
  (`a_replaced_cache_decorator_or_class_dunder_keeps_abstaining`), the
  async owner (`an_async_owner_keeps_abstaining`) and the bare `approx`
  default band (`a_bare_approx_is_read_with_pytests_default_band`,
  `an_unread_bare_approx_abstains_only_on_a_sub_tolerance_literal_nudge`,
  `numeric_literals_skip_identifiers_and_read_exponents`; #17641).

## Numeric factor reorders

A factor swap involving named operands retains the ordinary table-row reading
(#9815). Python `int`/`float` annotations and numeric defaults do not enforce
runtime operand types: custom `__mul__`/`__rmul__` methods can make the swap a
behavior change. Numeric test rows alone cannot establish global commutativity.
Order-sensitive repair guidance requests operands that distinguish multiplication
order; varying numeric rows alone cannot do so. Literal-only products have no
named table operand and keep their ordinary exact-oracle reading. This rule does
not infer local or module runtime types.

Guidance follows the changed product inside a container, and quoted `#` text
does not hide the expression. Exact binary swaps also read primitive finite
float rows. Integer literals are bounded to i128; mixed integer/float rows
require the integer to fit i32 before conversion, and the product must remain
finite. Calls, booleans, strings and nonfinite values are not numeric evidence.
This reading never flattens multiplication trees or assumes floating-point
associativity; unsupported rows retain the ordinary reading.

A direct whole-result table assertion can distinguish an independently changed
integer tuple or list sibling beside a factor swap. Credit this only for a
single-line replacement and a direct, undecorated simple owner with stable
parameters, a plain literal parametrization and a direct equality whose whole
old result matches an actual row while the new result differs. Unsupported
numeric comparisons and projected assertions do not establish this proof. A
test that rebinds a directly parametrized factor and has one admitted strong
assertion keeps the factor finding weak when the row no longer binds
that call value. The rebound-specific fallback applies only when the test has
one admitted strong assertion; prior handling of tests with multiple admitted
strong assertions is retained.

## Implementation Mapping

- `crates/ripr/src/analysis/language/python/approx_band.rs`: rule 21, the
  `pytest.approx` band reader (owner edit, band, owner definition and the
  argument binding).
- `crates/ripr/src/analysis/language/python/doctest_tests.rs` and
  `doctest_eval.rs`: rule 26, collection detection, example reading and the
  evaluator gate.
- `crates/ripr/src/analysis/language/python/helper_assertions.rs`: rule 27,
  the re-raising wrapper read beside the single-assert helper read, and
  the swallowing wrapper and assert-only helper read (amended); `admission.rs`
  applies the swallowing read in its body scan.
- `crates/ripr/src/analysis/language/python/oracles.rs`: assertion table,
  rules 1 to 3, 12, 14 and 15, and each assertion's gate text (rules 4
  and 13).
- `crates/ripr/src/analysis/language/python/related_tests.rs`:
  `strongest_assertion` and `RelatedTest` oracle text (rule 4), relation
  order, rules 7 and 13.
- `crates/ripr/src/analysis/language/python/sink_alignment.rs`: per
  assertion credit (rule 4) under the RIPR-SPEC-0224 family filter, the
  error-path gate (rule 6), rules 9 to 11 and the rule 17 credit branch.
- `crates/ripr/src/analysis/language/python/classify.rs`: the verdict
  ladder.
- `crates/ripr/src/analysis/language/python/exception_variant.rs`: rule 6's
  finding-specific class identity and changed-raise activation, applied by
  `classify.rs` with the original assertion's context and selected row.
- `crates/ripr/src/analysis/language/python/probe_shape.rs`: error-path
  family (rule 5), unchanged.
- `crates/ripr/src/analysis/language/python/static_limits.rs`: limit
  order and token detection (rule 8), the `property_based_test` condition
  (rule 19).
- `crates/ripr/src/analysis/language/python/boundary.rs`: offset operands
  (rule 16), and the strong owner calls rule 20 reads.
- `crates/ripr/src/analysis/language/python/term_activation.rs`: the
  changed call term and the guarded-return callee (rule 20).
- `crates/ripr/src/analysis/language/python/closure_argument.rs`: the
  short-circuiting local closure and its settled guard (rule 35).
- `crates/ripr/src/analysis/language/python/effect_alignment.rs`: effect
  channels (rule 17), including the called-parameter form and the
  argument-rewrite gate, and self-computed expected values (rule 18).
  `term_activation.rs` records the parameter an owner returns.
- `crates/ripr/src/analysis/language/python/hypothesis.rs` and
  `owners_tests.rs`: generated inputs and `@example` rows (rule 19).
- `crates/ripr/src/analysis/language/python/oracles.rs` (dead arms and
  swallowed `try` bodies, rule 23) and `test_activation.rs` (empty tables and
  module-level skips, rule 24), pinned by `unreachable_assertion_tests.rs` and
  the `py-trap-*` corpus cases.
- `crates/ripr/src/analysis/language/python/property_read.rs`: the R5a
  `property_read` relation and its Decision 10 credit, applied by
  `static_limits.rs` (L5) and `classify.rs`, pinned by
  `property_read_tests.rs` and `py-spec0233-ex30-property`.
- `crates/ripr/src/analysis/language/python/oracles.rs` (`is_property_compare`: idempotence and loop-variable identity
  checks, rule 25), pinned by `property_assertion_tests.rs` and the
  `py-grid-*-property` corpus cases.
- `crates/ripr/src/analysis/language/python/package_aliases.rs`: rule 33,
  pinned by `package_alias_tests.rs`.
- `crates/ripr/src/analysis/language/python/membership_activation.rs`:
  rule 34, read by `classify.rs` ahead of the boundary rule and pinned by
  `membership_activation_tests.rs`.
- `crates/ripr/src/analysis/language/python/except_clause.rs`: rule 37,
  pinned by `except_clause/tests.rs`.
- `crates/ripr/src/analysis/language/python/param_fixtures.rs` (literal
  `params=` rows and the unpack rewrite) with `fixtures.rs` (isolation) and
  `static_limits.rs` (direct parametrize argnames): L8, example 42.

## Metrics

- `python_oracle_reach_acceptance_mismatches`: acceptance examples whose
  kind, strength, relation or class differs from this spec, counted over
  both assertion orders and both test-name orders; must be zero.
