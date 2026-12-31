# RIPR-SPEC-0028: Python Preview Static Facts

Status: accepted

## Problem

The Python preview adapter must emit RIPR static facts from Python source
without depending on `mypy`, `pyright`, an import graph, or any runtime
tooling. Syntax-first facts are the contract; semantic enrichment is
explicitly deferred.

This spec defines the per-language behavior the adapter must produce. The
language-neutral boundary, the router, the output metadata, the opt-in
posture, and the cross-language non-goals live in
[RIPR-SPEC-0026: Language adapter contract](RIPR-SPEC-0026-language-adapter-contract.md).
The proposal context is
[RIPR-PROP-0001: Multi-Language Adapter Preview](../proposals/RIPR-PROP-0001-multi-language-adapter-preview.md).

## Behavior

The Python preview adapter is enabled by repo configuration:

```toml
[languages]
enabled = ["rust", "python"]
```

When enabled, it routes `*.py` files. It emits the same RIPR fact
families as the Rust adapter and tags each finding with
`language = "python"` and `language_status = "preview"`.

When `ripr.toml` is absent, Python project detection may also enable the
adapter for roots with markers such as `pyproject.toml`, `setup.py`,
`setup.cfg`, `requirements.txt`, `pytest.ini`, `tox.ini`, `noxfile.py`, or
non-generated regular Python files directly at the root or under `src/` or
`tests/`. `ripr init` preserves this selection when Python is compiled in and
warns when it is unavailable. Detection reads file presence, not contents, and
does not descend into arbitrary root child directories. An explicit `ripr.toml` remains
authoritative and can keep Python disabled. The LSP requests nonrecursive,
root-anchored Python presence events so creating, deleting or renaming the last
root source file reloads those defaults; generated names remain excluded.

The adapter is syntax-first. It must not depend on `mypy`, `pyright`, a
runtime test runner, or an import graph. When syntax-first analysis
cannot classify, the adapter emits an explicit `static_limit_kind`
instead of silently coercing to `no_static_path`.

## Inputs

- Python source files routed to this adapter.
- Diff spans inside those files.
- Repo configuration including `[languages] enabled` and any future
  Python-specific options layered on top of this spec.
- Python project marker filenames used only to decide whether missing-config
  roots should select Python preview analysis.

The adapter may observe project marker filenames, but it does not parse
`pyproject.toml` build metadata, install requirements, read virtualenv contents,
read generated stubs, or consume runtime test output.

Diff mode reads the workspace under a file-count cap
(`RIPR_PYTHON_MAX_WORKSPACE_FILES`) and byte budgets. The count cap refuses only
unchanged context: changed `.py` files are always kept. When the workspace
exceeds the cap, the rest of it is filled from the files that may reach the diff
(#10785): every `conftest.py` and the package `__init__.py` files above a
changed file; files whose text names a name a changed file defines (a `def` or
`class` name at any depth, a top-level assignment target, a word of a decorator
route literal) or a pytest fixture a reaching test module or `conftest.py`
defines over such a name (a `fixture as` decorator alias and an `import ... as`
alias of the name count, and fixture hosts are rescanned as fixture names join);
for a module-level change, files that import the
changed module, and for a `__dunder__` method change, files that import from a
package above it; and the workspace modules that a reaching test or a changed
file imports. A refused
file outside that set names nothing a related-test relation could match, so it
does not make the run partial. A refused file inside it is a named
`diff_scope_oversized` limitation that counts the refused reaching files and
says changed files were kept. A changed route literal with no fixed word in it
(`@app.get("/")`, `@app.get("/{item_id}")`), an unreadable changed file, a
fixture closure that does not settle, or a workspace past the scan's own file
bound keeps the earlier behavior: the earliest paths fill the cap and
every refusal is disclosed. The byte budgets still apply to changed files and
disclose their own refusals.

Diff mode reads Python source as UTF-8. When decoding fails, a PEP 263
declaration in a first-line comment, or in a second-line comment following a
blank or comment line, supplies the encoding name in the limitation. This
applies to changed modules and unchanged tests, including committed source.
A Latin-1 declaration over non-ASCII bytes also withholds evidence when the
bytes happen to form valid UTF-8 with a different meaning. The recovery
names the UTF-8 conversion and declaration update. The adapter samples up to
eight unchanged files with named declarations and counts the remaining
decode and I/O failures separately (#18141).

## Owner Facts

Owners the adapter must recognise:

- top-level `def` functions and `async def` functions
- nested functions only when they participate in changed behavior
- `class` definitions and their methods (regular, `@staticmethod`,
  `@classmethod`)
- decorated functions and methods; the decoration is preserved as
  syntactic context, not resolved semantically
- module-scope expressions whose right-hand side participates in changed
  behavior (when a probe attaches to the expression)

Owner kinds emitted in output (per RIPR-SPEC-0026):

- `function`, `method`, `class_method`, `module_function`.

The stable Python `probe.owner` identifier is language-qualified and
path-qualified:

```text
python:<normalized/path.py>::<qualified_owner>
```

Examples include `python:app/pricing.py::calculate_discount`,
`python:app/cart.py::Cart.apply_discount`,
`python:app/models.py::Invoice`, and
`python:app/settings.py::<module>`. Class owner findings may carry a
class-shaped `probe.owner` while omitting `owner_kind` until the shared
RIPR-SPEC-0026 owner-kind vocabulary explicitly adds a class value.

## Test and Assertion Facts

Known pytest skip/skipif/xfail marks and unittest controls in runner-honored
placements retain a related pointer but cannot contribute an oracle or boundary
input. Function-level unittest skip wraps the function under either runner;
unittest class skip flags and expected-failure metadata qualify only TestCase
tests. Those flags do not suppress ordinary pytest assertions. The relation is
`test_activation_unestablished`. Conditions are not evaluated: a visible false
conditional skip on a name or comparison remains uncertain within this bounded
static contract. The exception is a condition that is the boolean literal that
never triggers the mark (`skipif(False)`), which leaves the test active
(RIPR-SPEC-0238 rule 24).
Imported decorator aliases use the last explicit binding in the declaration-time
module/class scope, before test-body imports or later imports can shadow them.
A canonical-looking name explicitly imported from another module is not a
framework control. Unresolved canonical spellings remain conservative; arbitrary
assignment rebinding is not evaluated.
Unaliased dotted imports bind their root (`import unittest.mock` binds
`unittest`); explicit aliases bind the alias. Method body lookup keeps
its separate module/global scope; class-local imports are not method globals.
When no independent eligible test supplies a relation, report
`decorator_indirection` with the test activation reason and emit no repair
packet. A separate active test can still supply its own evidence. Module-level
`pytestmark`, custom decorator semantics and imported-base activation remain
outside this rule.

A guard in the test body is the body form of a conditional skip (#17881). It
counts when its condition names at least one thing and nothing the test
supplies: no parameter of the test (a fixture, a parametrize argument, `self`)
and no name the body binds. `if not os.environ.get("RUN_SLOW"): return`,
`if sys.platform == "plan9":` and a module flag are such conditions; they are
not evaluated. The test carries the control only when every assertion its body
shows is behind the guard: nested under the guarded `if` (unless the chain ends
in `else` and every branch asserts), or after a guarded `if` at the top level
of the body one of whose branches directly returns, calls `pytest.skip`,
`pytest.xfail` or `self.skipTest`, or raises `SkipTest`. One assertion, one
`raises`/`warns` block or one call that may assert in a helper (a bare name or
a `self.` method) outside the guard keeps the test active. So does a branch on
a test input (`if expected is None:`), on a computed local, and
`sys.version_info >= (3, N)` for `N` up to 8, a floor every supported
interpreter is past. A walrus, `global`, `nonlocal` or `match` in the body
leaves the test unread by this rule. An exit counts only when every condition
on the way to it reads outside names, so `elif expected is None: return` keeps
the test active. A name the test sets is the test's own from the point the
write runs on every path to the guard (#19466): a mutating method on it
(`os.environ.update(..)`), a `monkeypatch` method or a `mock.patch` family call
in the body that names it (`monkeypatch.setattr(sys, ..)`,
`patch.dict(os.environ, ..)`), or an attribute or item write (`sys.platform =
..`). A patch decorator is not read. A write after the guard, in one `if` arm
only, in an `except` handler, or in a `with` item whose block has ended does
not count; a write in a loop, `try` or `with` body, in both arms of an `if`, in
one arm whose other arm returns, skips, raises or calls `pytest.fail`, or in an
arm chosen by something the test supplies, does. So does the write that settles
the literal environment key its own `if` asks about: it fills in a missing key
(`if "K" not in os.environ:`), removes a present one, or sets one that is not
the string asked for (`if os.environ.get("K") != "1":`), where the condition is
one membership test, truth test or comparison with `None` or a string literal,
any default of the read is a literal, and a removal stands directly in the arm.
`setenv`/`delenv`, `os.environ["K"] = ..`, `os.environ.pop("K")`,
`.setdefault("K", ..)`, `.update({"K": ..})`, `monkeypatch.setitem(os.environ,
"K", ..)` and `patch.dict(os.environ, {"K": ..})` set only their literal key
`K`, which a later `os.environ.get("K")`, `os.getenv("K")`, `os.environ["K"]`
or `"K" in os.environ` or `"K" not in os.environ.keys()` reads. A write under
a key the reader cannot name as a literal does not settle other keys; only
`patch.dict` with `clear=True` or a mapping/key argument the reader cannot name
sets any key. `sys.argv = ..` does not set `sys` for `sys.platform`.
`expanduser` reads `HOME`. `expandvars` and any other use of `os` itself but
`os.name` do not count as set when only an unrelated environment key was
written. An exit under an outside condition inside a `for`, `with` or `try` body
treats following assertions like a top-level exit guard; a fixture call on a
`with` target does not persist after the block; `monkeypatch.undo()` drops
earlier writes the scan remembered. A read whose key the reader cannot name
is not settled by an unrelated literal key (#21368). An
exiting branch asserts first only when the assertion's block cannot swallow it:
a `with` body counts under `pytest.raises`-style blocks, `open`, the
`mock.patch` family, `tempfile` handles, `warnings.catch_warnings`, and calls
whose method name is `open`, `at_level`, `disabled`, `subTest` or `freeze_time`
(`path.open(..)`, `caplog.at_level(..)`, `capsys.disabled()`), or
`monkeypatch.context()`, and not under `contextlib.suppress` or any other
context manager, which may swallow it. An assertion under `contextlib.suppress`
of `AssertionError`, `Exception`, `BaseException` or an argument that is not a
plain name, or in a `try` whose first handler that catches an `AssertionError`
(a bare `except:` or one of these three, alone or in a tuple) only passes,
returns, skips, prints or warns, outside the guard does not keep the test
active. When such a block swallows an assertion or a call that may assert (by
bare name or on `self`, a statement of its own), a `pytest.fail` or a `raise`
of anything but a skip that the test reaches later outside it does, as in a
hand-written `pytest.raises`; so does a `pytest.fail` later in the block unless
it catches `BaseException`. In an `if`/`else` arm only the `try` form with a
`pytest.fail` in its body, or a `pytest.fail`, `self.fail` or `raise
AssertionError` in its `else`, is read. An arm of an `if`/`else` chain asserts
when an assertion, a `raise AssertionError` or a `pytest.fail` stands in it:
one nested under another outside condition counts only when that `if` asserts
on every branch too, and none after a nested statement that may return or skip
before it asserts counts. In a loop, a handler or a branch on something the
test supplies, an assertion counts as if it ran, and `pytest.fail` alone there,
or in a `try` with handlers or a `with` that may swallow it whose body holds no
such call, does not. A condition that calls a bare name (`if is_adult(18):`)
runs code the test imports and is not a guard. The finding reads
`test_activation_unresolved` with the guard's line and condition.

Oracle admission does not prove the absence of side effects. Expected-failure
bodies may execute, conditional skips may be inactive, and a pytest-skipped
function can be called directly by an active test or helper. The existing
whole-module constant-rebinding veto therefore remains conservative, including
writes in marked bodies. Independent active assertions retain their own oracle
identity; resolving their boundary still requires constants unaffected by
potential writes. Proving nonexecution of body effects requires a separate
execution-effect model.

Curated upstream `native_cases` in the existing Python real-repo corpus record
independent behavior/test-understanding controls without implying an analyzer
run. The ItsDangerous future-age case retains immutable upstream source/license,
the real defect/fix, original pytest fixture closure, a weak alternate observer,
skip and expected-failure controls. Native evidence does not establish current
static classifications, installed journeys, or support-tier promotion.

Test discovery:

- `pytest` test functions with the default `test` name prefix at module level
- pytest test methods with the same prefix under `class Test*`
- `unittest.TestCase` subclasses and their default `test`-prefixed methods,
  including classes that reach `TestCase` through a base defined in the same
  file, and the `test`-prefixed methods of a same-file mixin that a collected
  test class inherits (#4562), directly or through another same-file mixin.
  A mixin member is collected only when some collected subclass resolves it
  to that mixin along Python's C3 method resolution order: the subclass's
  own definition (a method or a `test_x = None` assignment) or an earlier
  class in that order wins, and an imported base, a base defined after the
  subclass or a redefined class name is unknown, so a member behind it is
  not collected. A collected mixin member is recorded under the subclass
  that runs it (`TestConsumer.test_shared`), the node id the runner accepts,
  once per such subclass. Only the last definition of a class name is
  collected.
  An uninherited mixin is not collected, nor a `Test*` class that pytest
  skips because it or a same-file ancestor defines `__init__` or `__new__`
  or is a dataclass
- the `test`-prefixed methods of a mixin written in a sibling test module
  that a top-level `unittest.TestCase` subclass inherits (#17852, #6650):
  `class LRUCacheTest(unittest.TestCase, CacheTestMixin)` with
  `from . import CacheTestMixin` (the package's `tests/__init__.py`) or
  `from .mixins import CacheTestMixin` (`tests/mixins.py`). The mixin's
  module reads each uncollected top-level class's members as tests of that
  class, with its own imports and module facts; the consumer's module
  records its class's first base it cannot see into, the members its class
  and earlier local bases already define, and its class and module controls.
  The workspace pass joins them under `LRUCacheTest.test_x`. The joined test
  keeps the file and lines its body is written in; its runnable selector
  and pytest's `python_files` rule read the consumer's module. It is read
  only when the base name and the mixin class are each their module's only
  binding of the name, the import names exactly one module file in the
  consumer's own directory (a second candidate on disk counts even when ripr
  did not read it), and no other opaque base precedes the mixin.
  A member the consumer or an earlier local base binds (a method, a nested
  class, or an assignment target, tuple, list and starred unpacking
  included) is not inherited; a class body with any statement whose
  bindings this read does not model (a loop, `with`, `if`, `try`, import,
  `del`, `match`, an assignment expression) inherits nothing from another
  module. The inherited test earns no credit unless a runner selects the
  consumer's module by name: unittest's `test*.py`, pytest's `test_*.py` or
  `*_test.py`, or a `python_files` option that every pytest section above the
  module sets and that matches it. A consumer in `tests/size_cases.py` under
  default discovery reads the `test_activation_unestablished` limit.
  The same limit applies when a class on either side may change the run: it
  replaces a `TestCase` member, its `setUp`, `setUpClass` or `setUpModule`
  does more than store values or call the parent hook (for a mixin, only when
  it is listed before `TestCase`, whose own members otherwise win), a decorator wraps one of those hooks,
  `setUpModule` is imported or assigned, it has a metaclass or
  a decorator that is not a recognized mark, another base is outside its
  module, a module-level statement or function names it (`CacheTest.test_x =
  None`), or the test reads through `self` a member that either class computes
  at run time (`want = size(1)`). A skip or xfail mark on the mixin or one of
  its bases controls the inherited test, and a local in the mixin's method that
  holds the changed code's own result (`want = size(1)`) is not an
  independent expectation.
  A substitution in the consumer's module (a patch started in its setup
  hooks, `setUpModule` or top-level code, or `tests.size = ...`) is read as if
  the test were written there.
  Such a test never supplies a repair placement: it is edited in one module
  and run through another, and a placement names one file for both. When it
  is the first runnable related test, the placement is withheld rather than
  passed to a later relation
- the `test`-prefixed methods of a top-level class whose unittest case base
  another module defines (#21496): `class StatsTest(WgerTestCase)` with
  `from tests.base import WgerTestCase`. The base is followed through project
  classes, re-exports, star imports and classes nested in a class
  (`ViewTestCases.ListViewTestCase`) until it reaches a unittest case class.
  A base outside the project counts when it has one of the unittest case names
  above, or when its full path is on a short list of library cases, such as
  `rest_framework.test.APITestCase`. The module path is read from the test's
  own directory and each directory above it, and must name exactly one file
  that ripr read. A class must be its module's only binding of the name.
  When any of this fails, the class is not collected, as before. The tests
  take the `test_activation_unresolved` limit and earn no credit when a
  project class on the way replaces a `TestCase` member such as `assertEqual`
  or `run`, has a class keyword, or has a setup hook that mentions a skip, a
  patch, `setattr`, `__dict__` or `addTypeEqualityFunc`. The same holds
  (amended 2026-12-30) for a class decorator other than Django's `override_settings`, `modify_settings` and
  `tag`, a decorated setup hook, `__unittest_skip__`, a lookup hook such as
  `__init_subclass__`, a method that stores over a `TestCase` member, a class
  body statement other than a definition or an assignment, a later statement
  of the module that names the class or a unittest case class
  (`unittest.TestCase.assertEqual = check`), and a base that ripr did not
  read and that stands before the case class. It also holds for `__test__`,
  for a `pytestmark` other than plain `pytest.mark` marks (`skip`, `skipif`,
  `xfail`, `usefixtures` and marks bound to other names refuse the credit),
  and for a pytest fixture on the class that mentions a skip, a patch or
  `setattr` or takes a fixture other than `request`, `db`, `tmp_path`,
  `capsys` or `caplog`. A setup hook that calls a helper which skips or
  patches is not seen (#22845). The `test*` methods that the imported base itself
  defines are not added to the class
- parametrized tests via `@pytest.mark.parametrize` (recognised
  syntactically)
- pytest fixture and parameter names captured from test function signatures
- fixture files matched by configured patterns (default: `test_*.py`
  and `*_test.py`; the configured pattern is part of the repo config
  cross-spec contract)
- framework-shaped verify commands for related tests when the static selector
  is known: `python -m pytest path::node` for pytest and
  `python -m unittest module.Class.test_method` for unittest. A literal dot
  in a unittest path component, after removing the `.py` extension, leaves
  module identity unresolved: omit that test's verify command while retaining
  related-test evidence. Repair placement uses the first oracle-eligible test
  in candidate order with a known verify command, or stays absent when none
  exists. For an error-path change the target is, in order: the first such
  test with an exception assertion but no strong one (a broad check that can
  be strengthened); else the first such test with any exception assertion;
  else the first such test. A test that never expects the error is the least
  likely to reach the changed raise, but this preference does not establish
  that the selected test reaches it (#17436). Repair-card and context/diagnostic-witness evidence describe that
  same selected file and test through one shared row resolver.
  When related rows share a file and bare method name, placement carries the
  selected source line as evidence so the card can distinguish them. Older
  reports without that line require a unique matching row to establish card
  identity. An incomplete, malformed, or ambiguous declared identity cannot
  borrow a differently ranked test's oracle. With no declared repair target,
  the diagnostic witness retains its existing related-test fallback.
  Shell quoting cannot preserve such
  a dot against unittest's module splitting. Ordinary quoted paths and pytest
  file selectors retain their existing behavior. The pytest form
  runs through `python -m` so the working directory is on `sys.path` and a
  flat-layout package at the repository root imports without a `pythonpath`
  setting; bare `pytest path::node` fails collection there with
  `ModuleNotFoundError`. Both forms spell the interpreter `python`, which names
  the virtual environment's interpreter on every platform when one is active;
  the next item replaces it with a project venv interpreter when one exists
- the pytest verify route's interpreter and confidence are decided once by the
  Python producer, before findings leave the adapter (#13801). When the
  selected root holds a project `.venv/bin/python` or `venv/bin/python`
  (POSIX only; Windows keeps `python`), every generated pytest command
  (`suggested_verify_command` and each `test_verify_command`) names that
  root-relative interpreter, for example
  `.venv/bin/python -m pytest path::node`. The venv's pytest is read
  statically from its `site-packages` listing and `pyvenv.cfg`; nothing in
  the checkout is executed. `suggested_verify_command_confidence` stays at the
  classifier's value when pytest is present, becomes `low` when the venv
  statically lacks pytest, and `medium` when its layout cannot be read
  statically (system site-packages included, ambiguous `lib/python3.X`); the
  fact rides as `suggested_verify_venv_pytest: present|missing|unknown`.
  On Windows, a project `.venv/Scripts/python.exe` or `venv/Scripts/python.exe`
  caps the suggested PATH pytest command at `medium` because PATH may select
  a different interpreter from the project venv (#17657).
  With no project venv the command keeps PATH `python` at its existing
  confidence: a static producer cannot know whether system Python has pytest,
  and a runtime probe would make reports and goldens host-dependent, so
  `ripr doctor` checks PATH `python -m pytest` instead when there is no
  project venv; with a venv, doctor reads the same static venv facts
  (RIPR-SPEC-0007). The
  unittest route names the same venv interpreter (#20823): the test imports
  the project's dependencies there, and in a uv workspace PATH `python` has
  none of them. `unittest` ships with every interpreter, so this changes no
  confidence and adds no fact. `python manage.py test` keeps PATH `python`.
  JSON (`evidence`, `repair_placement`,
  `python_repair_card`), SARIF, GitHub, human, pilot and MCP gap evidence all
  carry this one decision; renderers never read the filesystem, and the
  native pytest route accepts only `python`, `.venv/bin/python` or
  `venv/bin/python` as its program
- the language server publishes `python_repair_card` in a finding's diagnostic
  data only when the shared validator admits its record, the same decision
  behind the repair start `ripr check` prints (#21064). The Quick Fix `Copy
  Python repair instructions for an AI agent (advisory)` renders that card,
  and `ripr: Start Current Repair` runs it when the finding has no gap or seam
  record. A card the validator refuses stays in check JSON and offers no
  editor action
- Django's `SimpleTestCase`, `TransactionTestCase`, `LiveServerTestCase` and
  `StaticLiveServerTestCase` are collected as unittest case bases like
  `TestCase` (#17441)
- a `src/`-layout project (packages under `src/`, no `src/__init__.py`)
  imports its own package only when something puts it on the import path
  (#15619). When nothing statically does, a pytest route run from that
  project directory drops from `high` to `medium`, because it fails with
  `found no collectors` until the project is installed. Established means a
  pytest `pythonpath` setting naming `src` (`pyproject.toml`, `pytest.ini`,
  `setup.cfg`, `tox.ini`), a `conftest.py` pytest loads for the test (the
  project directory and every directory down to the test's) whose code
  calls `sys.path.insert`, `append` or `extend` with a path that resolves to
  the project's own `src` (rebuilt from the call's string literals, relative
  to the project directory, or to the conftest's directory when it starts
  from `__file__`, then resolved through the file system so a symlink before
  `..` is followed; `'vendor/src'`, a missing directory or another project's
  absolute `src` does not count), or the project venv's `site-packages` holding the package, an
  `__editable__` hook or a `.pth` naming a `src` directory. The cap is
  skipped only when the test file and those `conftest.py` files are read
  and none may need `src` on the import path: `python -m pytest` puts the
  project directory on `sys.path`, so `from src.pkg import ...` resolves
  `src` as a namespace package and keeps `high`. The files are read with the
  Python lexer, so strings, comments, continuations and one-line compound
  statements are handled as Python handles them (#17314). It fails closed: a
  bare import of a `src` package, an import of a helper module beside the
  project or test (relative imports included), `importlib.import_module` or
  `__import__` of such a module or of anything but a complete plain string
  literal, the name `pytest_plugins` in code, a literal write to the current
  module's plugin key (#17320), and a test or conftest file
  that cannot be read or tokenized all keep the cap. An unreadable or
  untokenizable module keeps the cap even beside path evidence (#17321).
  The plugin check recognizes a literal `pytest_plugins` key assigned through
  `globals()` or `sys.modules[__name__].__dict__`, and a literal attribute
  set by `setattr(sys.modules[__name__], ...)`. A single text literal is
  compared by its decoded value, including Unicode prefixes and raw-string
  semantics. The check does not resolve aliases
  or computed keys. A string mention alone supplies no plugin evidence.
  `yield from` is not read as an import, and an f-string whose text holds
  `__import__` or `import_module` counts as a dynamic import. A path edit is
  rebuilt only from plain literals, the f-string form below, a `__file__` base with `dirname`,
  `parent` or exactly `parents[<integer>]` steps, known path helpers in
  their own role (a function called, an attribute after `.`, a module before
  `.`), and module-level names bound to such a path by one top-level
  `NAME = expr` before the edit
  (`ROOT = Path(__file__).resolve().parent.parent`). The name check fails
  closed: every other appearance must be a read in an assignment's right
  side, a `sys.path` edit's arguments, an `if`/`elif`/`while` condition, an
  `assert` or `return` expression or an expression statement, with no `=`,
  `:=`, `for`, `lambda` or `yield` in that span. Any other appearance (an
  import list, a `case` pattern, an augmented, tuple, annotated, `for` or
  `with ... as` target, a parameter, `global`, `del`, a keyword argument)
  leaves the name unread, as does the name's spelling inside any string
  literal other than a docstring statement of plain literals or an f-string's
  bare-name field. A local module import between the binding and use of a
  path name can replace that binding in the conftest module. Such a use does
  not establish the path, while a completed edit or a later binding can
  still establish it (#17424).
  An f-string path is read only as `f'{NAME}/rest'` for such a name. For an
  edit that runs once at the top level (no `def`, `lambda`, `class`, `for`,
  `while`, `if`, `async` or `:=` anywhere on its logical line), only the module text
  before the edit is read, so a later assignment or reflection does not
  untrust the name; any other edit reads the whole module. A module that names `globals`, `vars`, `locals`, `setattr`,
  `delattr`, `getattr`, `exec`, `eval`, `__dict__`, `modules`, `_getframe`,
  `f_globals`, `f_locals`, `builtins`, `__builtins__`, `__import__` or
  `import_module`, or star-imports, trusts no name. A list, set, dict or tuple value is not
  a path. `extend` is read only from a list or tuple literal, each item a
  separate entry. A `Path` object not wrapped in `str(...)` adds nothing, because the
  path-based finder ignores non-string entries. Concatenation, formatting,
  adjacent literals and any other name are not evidence.
  For a nested project
  the test path is taken relative to that project. A test file
  under `src/` is left alone: pytest's default import mode puts its package
  root on `sys.path`
- a test module that imports `django` fails with `ImproperlyConfigured`
  under the printed command unless something names the settings module for
  the run (#17400). When nothing statically does, the pytest or unittest
  route drops to `low` and gains
  `suggested_verify_django_settings: unconfigured`. A module names the
  settings when its code writes the string literal
  `"DJANGO_SETTINGS_MODULE"` into the environment
  (`os.environ["DJANGO_SETTINGS_MODULE"] = ...`,
  `os.environ.setdefault(...)` or a key of the dict passed to
  `os.environ.update(...)`) or calls `settings.configure(`; a read
  (`os.environ[...]`, `.get(...)`, `os.getenv(...)`, `in os.environ`), a
  message, an aliased environment receiver, or `os.putenv(...)` (which
  leaves `os.environ`, the mapping Django reads, unchanged) does not
  (#17837). For
  `python -m unittest`, established means the test module and the package
  `__init__.py` files between the project directory and the test both name
  the settings and call `django.setup()`: setting the variable alone does
  not load the installed apps, so a test that imports models fails with
  `AppRegistryNotReady`. For `python -m pytest`, pytest-django sets Django
  up, so naming the settings in the test module or a `conftest.py` pytest
  loads for the test is enough, and so is the one configuration file pytest
  selects. pytest never merges configuration files: from the test's
  directory up to the project directory, the first directory with a
  matching file decides, and within it `pytest.toml`, `.pytest.toml`,
  `pytest.ini` or `.pytest.ini` always match, then `pyproject.toml` with
  `[tool.pytest]` or `[tool.pytest.ini_options]`, `tox.ini` with
  `[pytest]` and `setup.cfg` with `[tool:pytest]`. That file's pytest
  section must set pytest-django's `DJANGO_SETTINGS_MODULE` or pass
  `--ds`; an entry in a file pytest does not select, a tox `setenv` or a
  comment does not count, and a file above the project directory is not
  read. A settings write, `settings.configure(` call or `django.setup()`
  call counts only where loading the file runs it (#18643): at module level
  or in a class body, or in a module-level function that such code calls by
  its bare name (followed through further bare-name calls); in a
  `conftest.py`, a module-level `pytest_*` hook function also counts,
  because pytest calls it. A function nothing calls on import, a method,
  and the suite of `if __name__ == "__main__":` configure nothing for an
  imported module. A function reached only through an attribute, a
  decorator or a fixture is not followed. Files are read with the Python
  lexer; nothing is imported or run. A settings module exported in the user's shell, a project runner
  such as `runtests.py`, and a test that reaches Django only through a
  project helper module are not seen, so the route keeps its command and
  the cap only lowers confidence
- a Django project's own runner is `python manage.py test <label>` (#18098).
  When the route would be `python -m unittest <label>`, the test module
  imports `django`, and the directory the command runs from (the root, or a
  nested project's directory) holds a `manage.py` whose code imports
  `django` and writes `"DJANGO_SETTINGS_MODULE"` (the write forms above)
  where running the file as the script reaches it (module level, the
  `__main__` guard, or a function either calls, #18643),
  the command becomes `python manage.py test <label>` with the same
  shell-quoted label, as do the per-test lines for the same module. A test
  module that already runs under unittest (its modules name the settings
  and call `django.setup()`) keeps its route. The
  route is `medium`, never `high`, and gains
  `suggested_verify_django_settings: manage_py`: the settings module's
  imports and database are not established statically, and a project that
  tests under another settings module needs `--settings`, which is left to
  the user. A pytest route (pytest-django) is unchanged. The editor command
  validator accepts `python manage.py test` with workspace-local labels
  only; options and other management commands stay refused

The default name prefix is case-sensitive and does not require an underscore:
`test`, `testCamelCase`, and `test_with_underscore` all qualify. `_test_private`,
`contest`, and `TestWrongCase` do not. The prefix rule applies to both `def`
and `async def`; it does not change test-file or class selection. Custom
`python_functions` patterns, modified `TestLoader.testMethodPrefix` values,
and collection hooks are not resolved by this syntax-only collector.

Assertions / oracles the adapter must recognise:

The repair-routing lane preserves a conservative internal oracle shape for
pytest and unittest facts without expanding the shared public `OracleKind`
vocabulary. That shape distinguishes exact assertions, boundary comparisons,
exception assertions, dict/object field assertions, output assertions through
`caplog.text` / `capsys.readouterr().out` / stdout-stderr-output attributes,
status-code and exit-code assertions, broad smoke assertions, reach-only tests,
mock expectations, and custom `assert_*` helpers.

- bare `assert expr` â†’ smoke oracle
  - exception (#9542): a bare `assert f(lit, ..)` / `assert not f(lit, ..)` whose
    single resolved workspace function owner provably returns `bool` is an
    exact pin, read as `f(lit, ..) == True` / `== False`; any ambiguity, patching
    or non-literal argument stays smoke, except a plain name that is a direct,
    settled pytest parametrize argname of the test with recorded cases, rebound
    nowhere in the body (no statement binding and no `:=`) and not a
    Hypothesis input (#15310), which counts as the row's literal. A bare
    `assert recv.m(lit, ..)` / `assert not recv.m(..)` is read the same way when
    `recv` is an inline `Cls(..)` or a local whose only binding in the test
    function is one top-level `name = Cls(..)` before the assertion and the
    local appears nowhere else in the function but as the receiver of such
    assertions on the same method (no alias, container, argument, attribute
    read or write, or call of another method on it, asserted or not), every constructor argument is a literal,
    `Cls` is imported from the module of the one workspace class that owns the
    method, and the method provably returns `bool` (#18687). The class has no
    decorator, keyword, base other than `object`, `__new__` or
    `__getattribute__`, and its module does not replace the method (`X.m = ..`,
    `del X.m`, `setattr(`); a fixture, parameter, attribute, factory result,
    dotted constructor or non-literal constructor argument stays smoke. A class
    `__init__` must only store a parameter or a literal in `self.<name>`; any
    call, control flow or `super()` there refuses. Any attribute write whose
    name is the method or a dunder (`X.__new__ = ..`, `X.__init__ = ..`) or
    whose target path starts at the class or an alias of it (`X.at = ..`; an
    alias is a plain or annotated `A = X` or an import `as A` of it),
    and the text `__class__`, `setattr(`, `__setattr__` or `__dict__`, refuse when
    found anywhere in the owner module, the whole test file or a package
    `__init__.py` above the owner file. A call of a known-bool builtin
    (`isinstance`, `callable`, `hasattr`, `issubclass`)
    counts as a `bool` operand; so does a string predicate (`startswith`,
    `endswith`, `isdigit`, ..) on a `str` or `bytes` literal, but not on a name
    or attribute, whose type nothing establishes, and only with a literal
    argument of the receiver's kind (`"abc".startswith(prefix)` raises on a
    non-string `prefix`). Residual, not established: a
    custom `__eq__` returning a non-bool, a lying `-> bool` annotation, and
    rewrites from a module other than those three. The patch veto is narrowed
    only to a closed allow-list (#10391): a test file keeps the credit when
    every occurrence of a name containing `patch`, `mock`, `Mock`, `setattr`,
    `delattr` or `monkey` is an exact `monkeypatch.setenv(` / `delenv(` /
    `chdir(` call on an injected pytest test/fixture parameter (no default,
    rebinding, or explicit supplying call), a directly assigned zero-argument constructor from an
    unshadowed `unittest.mock` import (`Mock`, `MagicMock`, ..), an `import` /
    `from .. import` statement without `as`, a formal parameter, a recognized
    imported fixture type annotation, or an inert string statement, with no
    argument naming the callee or owner. Inspection such as
    `handle.assert_not_called()` remains allowed; marker-bearing inspection/reset
    calls require a direct, unrebound zero-argument mock construction. Comprehension
    bindings cannot borrow an import or constructor from a different scope.
    Environment and mock calls admit only inert literal arguments: `chdir` may
    invoke `__fspath__`, `setenv` may invoke `__str__`, and mock comparisons may
    invoke `__eq__`. Mock configuration, escaping references, and retained call
    results retain the veto; admitted mock calls are complete discarded expressions.
    Constructor arguments can replace inspection methods, so they retain the veto. Arbitrary
    receivers do not qualify by an `assert` prefix or constructor suffix. Defaults and annotations are executable expressions,
    and all formatted strings retain the veto because their executable expressions
    are hidden from this token scan. Non-ASCII identifiers also retain the veto:
    this scan does not implement Python's NFKC identifier normalization. Patch-route
    calls (`patch`, `setattr`, `delattr`, `patch.object`, `patch.dict`, `patch.multiple`,
    and similar) fail closed only when their arguments name the callee or owner or hide
    the target; the same call patching another symbol in the module does not withhold
    credit. Everything else keeps the credit withheld: any other patch-like reference
    or alias (`swap = ..`, unauthenticated environment/mock use, `monkeypatch.context()`,
    `mocker.spy`, `partial(..)`, `yield from [swap := ..]`), any string outside a
    docstring that contains `patch`, `mock`, `setattr`, `delattr`, `setitem`, `delitem`,
    `spy` or `monkey`, any use of `getattr`, `__getattribute__`, `getfixturevalue`,
    `__import__`, `__builtins__`, `builtins`, `__self__`, `partial`,
    `setitem`, `delitem`, `spy`, `context` or `syspath_prepend`, a string
    argument with a backslash, an f-string, adjacent literals, `*args` /
    `**kwargs`, `autospec`, and file-wide `globals(`, `locals(`, `vars(`,
    `exec(`, `eval(`, `__code__`, `__dict__`, `__globals__`, `sys.modules` and
    `importlib`. Accepted residuals, not detected by this pass: conftest
    autouse fixtures that patch the callee, a collaborator patched out of
    sight, and a direct `rules.f = fake` assignment (caught by the binding
    scan, not by patch reading).
- For repair placement only, an uncredited truthiness assertion such as
  `self.assertFalse(mi.exactly_n([], -1))` can already exercise the changed
  comparison boundary (#17344). Accept a dotted call only when the imported
  module or a package re-export identifies the owner and the assertion is
  the only owner call on its line. When the boundary reader places that
  call on the boundary, keep the weak verdict and direct the user to run
  the existing test before suggesting another assertion.
- `assert a == b` â†’ exact-value oracle; `assert a != b` and other
  non-equality comparisons â†’ relational check, weak
- `assert isinstance(value, SomeType)` â†’ relational check, weak
- `pytest.raises(...)` context manager â†’ error-path oracle
- `self.assertEqual(a, b)` â†’ exact-value oracle; `assertNotEqual` â†’
  relational check, weak
- `self.assertRaises(...)` â†’ error-path oracle
- `self.assertListEqual(owner(), [literal elements])` supplies strong exact-value
  evidence for a whole returned list, including short numeric element changes.
  Valid whitespace and grouping parentheses in the direct callee preserve its
  parsed identity, including imported aliases and module-qualified free calls.
  This bounded shape requires a module-level direct canonical `unittest.TestCase` or imported
  `TestCase` base, no additional bases, class hooks/assignments/decorators, and an
  ordinary `self` method with that call as its only statement. Both positional
  operands are required; message arguments, slices, nonliteral expectations,
  custom receivers, inherited wrappers and visible framework rebinding remain
  unknown helpers. Visible owner rebinding cannot supply sink alignment. Credit
  also requires the asserted operand to make a zero-argument call to the
  same imported free-function owner through a bare or dotted static name.
  Computed callees such as `owner().method()` or `owner()()` remain unknown
  helpers. The assertion row binds its declaration line as well as file/name;
  matching expected literals in another row
  or a nested wrapper cannot supply sink alignment. Skip and parser limitations
  remain governed by their existing admission paths.
  Whole-list credit additionally requires old/new literal-list returns with a
  different length or a same-type scalar constant that compares differently.
  Equal spellings/values and mixed scalar types (including Python-equal `1`,
  `True` and `1.0`) remain uncredited; numeric coercions and nonliteral return
  elements are not evaluated by this bounded path. An unproved list-equality
  change retains the finding and limitation without inventing a missing exact
  assertion, typed repair placement or repair card.
- `self.assertTrue(...)` / `assertFalse(...)` → smoke oracle, except the bounded bool-owner exception below
  `assert f(..) is True|False` (one `is`, either operand order) is an exact
  identity pin for any owner and arguments (#15250), like `== True|False`.
  A standalone `assert f(..) is None` or `assert None is f(..)` records an
  exact result pin (#18100 J2). For a single-line replacement, an assertion
  on a direct imported free-function call with literal positional inputs
  establishes discrimination when the call returns None on one side and
  raises or returns another literal on the other. A raise counts only when
  it names an ordinary builtin exception class (for example `ValueError`)
  with literal arguments and no cause, in a module that does not bind that
  name. A runner skip (`unittest.SkipTest`, `pytest.skip.Exception` or a
  local subclass) skips the test instead of failing it, so it, a bare
  re-raise, a computed argument or cause, and a `BaseException` exit such as
  `SystemExit` leave the outcome unresolved. The assertion must be a
  direct statement reached after at most literal expressions, simple local
  assignments of literals, or `pass`. A surrounding exception handler or context
  manager can absorb a raise. Inline comments and multiline formatting do
  not change its parsed call, and a fully supplied argument supersedes a
  literal default. An edit that renames or reorders the parameter list leaves
  the outcome unresolved. The reader follows string equality and literal string
  membership guards, ordering comparisons against a number literal when the
  call's input is a number literal (#19071), a bare return, a return of an
  unrebound parameter (the call's literal) and falling off the end of the
  function. When the direct call's predicate
  path is unreadable, a named static limit records the existing return pin.
  When the existing input gives the same result on both versions, the
  finding names the existing pin. It suggests a concrete alternative input
  only when a literal from the changed guard demonstrably distinguishes
  the two versions. The assertion alone cannot establish exposure to a side
  effect or to two equal None outcomes.
  Bool-owner exception (#13620): `self.assertTrue(f(lit, ..))`,
  `self.assertFalse(f(lit, ..))` and `self.assertIs(f(lit, ..), True|False)`
  are re-read as `f(lit, ..) == True|False` exact pins only when `f` is a
  unique function owner that provably returns a `bool` (annotated `-> bool`,
  or a single `return <comparison>`), every argument is a literal, the test
  file does not patch or rebind `f`, and, for the unittest forms, the file
  defines none of `assertTrue`/`assertFalse`/`assertIs`/`assertEqual` and every
  class base is `unittest.TestCase` or `TestCase` imported from `unittest`.
  The file must also not hand the class, or a same-file base, on as a value
  (#17880): `helpers.soften(AgeChecks)` or `patched = [AgeChecks]` gives code
  this scan cannot see the class object, which may install its own
  `assertTrue`. Any mention outside comments and strings other than the
  `class` statement, a class base, a call of the class, a plain (non-dunder)
  attribute read or the first argument of `super(` counts as handing it on.
  A class decorator other than `unittest.skip`, `skipIf`, `skipUnless` or
  `expectedFailure` (spelled through `unittest`), `type(self` or `__class__`
  anywhere in the file, and text the lexer cannot follow to the end refuse
  the same way. An instance handed on (`soften(AgeChecks("test_x"))`), `cls`
  handed on from a classmethod such as `setUpClass`, the module handed on
  (`sys.modules[__name__]`, `globals()`) and a class patched from another
  file are not detected.
  `is not`, `isinstance`, `assertIsNot`, `assertIsNotNone`, bare
  truthiness on a non-bool owner and non-literal arguments stay uncredited
  (the pytest `is True` / `is False` forms take the #15310 parametrize-argname
  exception above; the unittest forms never do).
  `assertIs(x, True|False)` is recorded as a weak assertion otherwise.
- Independent evidence of a missing strong boundary check takes precedence
  over the static limit for an unreadable `is None` predicate path (#21964).
  A validator's first guard must move a numeric bound on a parameter,
  raise an ordinary builtin exception on one arm and complete normally on
  the other. The latter may fall through, return a literal or use a literal
  dictionary's `get` with the compared number as its only argument. Other
  expressions can raise the same exception as the guard. The boundary
  reader must supply a separating input. Every related call must take
  the same branch on both versions, even if its return goes unused. This
  requires direct literal arguments with no unaccounted paths through
  helpers or imports. The `weakly_exposed` finding retains the boundary
  reason, the input and the return evidence. An unresolved return
  keeps `unknown` alignment with reason `unresolved_none_result` and cannot
  authorize agent delegation. Unplaced inputs keep their existing limit.
- `mock.assert_called*` family (`assert_called_once_with`,
  `assert_called_with`, `assert_called`, `assert_not_called`) â†’
  side-effect/call oracle
- `unittest.mock` patches recognised syntactically as call-context only

A class-only `pytest.raises(NewError)` can supply finding-specific
`exact_error_variant` / strong evidence for a sole-line change from
`raise OldError(...)` to `raise NewError(...)` (#12952). Both classes must be
inert, distinct direct subclasses of the unshadowed builtin `Exception` in
the owner's module. The test must import the new class and owner directly
without aliases, using the same module spelling for both names, and its own
context must call the owner with literal inputs
that provably reach the exact changed raise. A complete current workspace
scan must also establish that no source module, package initializer or
compiled module at the bounded import roots shadows `pytest`; canonical
import spelling alone supplies no framework identity. This admission fact is
recomputed on each check, including when source facts come from the cache.
The bounded reading and its refusals are specified in RIPR-SPEC-0238 rule 6.
It preserves that assertion's context in sink alignment, including when
another strong assertion exists in the test; it does not change the global
grade of class-only exception tests.

The bounded readings receive a separate, default-false module-import fact
from the current workspace. It checks the raw foreign-module view before the
legacy configured-path refusal is applied, then checks every admitted dotted
spelling physically at every known root. Source modules, source prefixes,
package initializers, compiled code, unreadable paths and parent symlinks can
all withhold that fact, including files omitted from source discovery. Each
path component must be one ASCII module identifier; a standard-library
module spelling cannot identify a workspace replacement. Package initializers
must be scanned, regular files containing only comments, docstrings or
`pass`; namespace package parents are outside this reading, apart from the
top-level `src` layout directory. The fact is kept only for the current run.

The existing import-configuration refusal remains unchanged for legacy
module-value passes. These bounded readings can additionally admit exactly
the root `pyproject.toml`'s `[tool.pytest.ini_options] pythonpath = ["src"]`
when that physical, non-symlink root is already scanned and contains the
changed module. No other pytest/tox configuration file, path setting,
`addopts`, path alias, extra entry or unread root is admitted by this
exception. The configuration read is bounded to 64 KiB and initializer
directory checks to 4096 entries. Unchecked bytecode remains a refusal.
This admits the canonical `src/fx/core.py` benchmark without accepting a
flat `fx/core.py` owner merely because an unrelated `src` directory exists.

Related-test heuristics mirror the Rust and TypeScript adapters: changed
owner name match, import-reference match, file-path proximity, and
syntactic call proximity. Direct owner calls must be token-aware. Module
import aliases may match attribute calls such as `pricing.apply_discount(...)`;
arbitrary object method calls must not be treated as related to a top-level
function owner unless the changed owner is itself a method or class method.
Free-function module identity compares a `from M import name` source module
with the owner's dotted module path by exact equality. An owner below a
directory named `src` (the PyPA src layout, including monorepo
`packages/<pkg>/src/`) also matches the dotted path below that `src` import
root, so `from pricing.discounts import f` identifies `src/pricing/discounts.py`
while the repository-relative `src.pricing.discounts` form still matches. An
owner inside a nested project (the nearest non-root ancestor holding
`pyproject.toml`, `setup.py`, `setup.cfg`, `pytest.ini` or `tox.ini`) also
matches its project-relative dotted path, so `from core import f` in
`svc/b/tests` identifies `svc/b/core.py` (#13675). That name identifies the
owner only for a test under the same project root; the repository-root `lib/`
import root is not applied inside a project, and a name another file of the
same project also yields (`pkg.py` beside `pkg/__init__.py`) identifies
neither. Repository scans record the same project-relative names and test-local module shadows as diff checks (they do not run the src-layout ambiguity or rival-definition passes, so a rival root's module is withheld there by the project-root gate alone), except that a capped or discovery-incomplete scan records no project-relative names, and a
package `__init__.py` of the owner's own project that re-exports the owner is
also known by its project-relative name (`from pkg import f` for
`svc/b/pkg/__init__.py`), under the same project-root gate (#13737). That
initializer may itself name the owner's module by an absolute project-relative
import (`from pkg.core import f` in `svc/b/pkg/__init__.py`) in both modes when
the initializer and the module sit in the same project and no other source file
yields that dotted name under any repository- or project-relative path (a
repo-root `pkg/core.py`, a sibling project's or a src-layout one), every parent
name (`pkg`) is yielded only by a package `__init__.py` holding the module or by
nothing (a plain `pkg.py` is what `import pkg` loads instead), and the run's
file inventory is complete (a capped walk without the reach scan follows no such
name); otherwise the re-export is not followed. A rival star import, spelled
relatively, repository-relatively or project-relatively (`from pkg.other import
*`), withholds the re-export when the star source defines the name or may bind
it by an import or assignment of its own (`from .rival import limit`): its body
is read, and an unreadable, dynamically written or star-importing source, or an
`__all__` this reader cannot evaluate, fails closed. A dotted
project-relative name of an installable project (`pyproject.toml`, `setup.py`
or `setup.cfg`; a `pytest.ini` or `tox.ini` only configures a test run) that no
other workspace file yields under any import root is the name the project is
installed under (`liba.mathx` for `libs/a/liba/mathx.py`), so it identifies
the owner from a test of any project, as a src-layout name does (#17534).
Another workspace file whose path ends with the name
(`libs/b/lib/liba/mathx.py`) withholds this: a test run can put any directory
on `sys.path` ahead of the install (a pytest `pythonpath` entry, a
`conftest.py` path insert), so that file may be the one loaded (#17879). A
bare one-segment name (`core`) keeps the project-root gate, except the name of
a package directory at the root of an installable project (`liba` for
`libs/a/liba/__init__.py`, #22751): it is the installed name too, so `from liba
import scale` in `libs/b/tests` reaches what that `__init__.py` defines or
re-exports. Any module file or package of the name outside that directory
(`libs/b/liba.py`, `tools/liba/`) withholds it, and `src`, `test` and `tests` are
never such names. Neither is a package named like a standard library module
(`libs/a/math/`), dotted or not, because Python loads its own. An `__init__.py` of another project (`from liba.mathx import
scale` in `libs/b/libb/__init__.py`) re-exports the owner when it imports it by an
installed name, and `libb` then names it under `libs/b`'s own root gate
(#22752). In diff checks, a
test in a rival project that imports the owner's name from that project's own
module of a shared name (`from common.util import norm` in `libs/b`, where
`libs/b/common/util.py` defines `norm`) exercises the rival, so it is not a
related test of the owner (#17534). Bare file stems and arbitrary path suffixes never count as module
identity.
A src-layout short name that a plain module of the same project also produces
(a repository-root `core.py`, or `<project>/core.py` beside `<project>/src/`)
identifies neither module from any test (#13745).
A workspace module of the same top-level name (not necessarily test-named) in a
directory pytest's prepend import mode puts ahead on `sys.path` for that test
means a bare import of that name is not the owner's for that test (#13706). The
directory set is the basedir of the test's directory (the first ancestor,
inclusive, without an `__init__.py`), the same basedir for each `conftest.py`
at or above the test, the same basedir for each directory above the test, up
to and including its nearest project root, that holds a module pytest collects
by default (`test_*.py`, `*_test.py`; a run that collects that directory
inserts it, #14083), and the repository root; package directories themselves
are not on `sys.path` and are not included. Collection order and a run of the
test's subdirectory alone (which does not collect the modules above it) are not
modeled, nor are sibling directories collected in the same run.
Known limits of this pass: directories a pytest `pythonpath` setting
(`pytest.ini`, `[tool.pytest.ini_options]`, `tox.ini`, `setup.cfg`) puts ahead on
`sys.path` are not read, so a shadowing module reachable only through one is not
detected; the model is one pytest invocation per project, so cross-project
`sys.path` and `sys.modules` effects of a repository-wide run are not modeled,
nor is a subproject directory used as the working directory.
The module-attribute sites go through the same identity gate (#14035): a module
constant read as `pricing.LIMIT` binds a boundary value, `table.Table` after
`import table` witnesses the owner's class for the same-class transitive-reach
limitation, and the target prefix of a `patch("clock.time.time",
return_value=...)` substitution or of a callee-only patch such as
`patch("pricing.rate", return_value=3)` names the owner's module only while
that module name identifies the owner for the test, so a test-local shadow
(#13706) or a rival src-layout module (#4566) of that name gives none of them.
The module-constant boundary and the `patch` target also accept the owner's
project-relative names (#13675) under the same gate: `pricing.LIMIT` or
`patch("clock.time.time", ...)` in a test of the owner's nested project names
`svc/b/pricing.py` or `svc/b/clock.py`. A package that only re-exports the
owner's class is never taken as its defining module there: `pkg.LIMIT` reads the
initializer's own namespace.
The source-import reachability walk of `imported_call_operator` is deliberately
not gated: a stricter walk would find fewer withholding operator definitions
and so widen credit.
A test that imports a free-function owner's name from a workspace module that
defines its own function of that name, when no import reaches the owner's module,
is not related to the owner even if its call text matches the name (#8759). The
evidence must be affirmative: the import's source module is exactly the module
path of another workspace source file defining the same free function. A file
named like a test (`pkg/names_end_in_test.py`, `tests/helpers.py`) counts only
when its function does its own work (#20405): the function, and each definition
of the file it uses, reads nothing but its own names, builtins that compute and
standard library modules that start no other code, and calls no parameter, nor a
method of one other than a text or collection method. A helper that wraps an
operation under its own name (`return Client().post("/quote", total)`) may run
the owner, so it rules nothing out. Nor does one whose names the file replaces
with anything it does not read here (`K.go = base`, `setattr(os, "sep", base)`,
a helper called for that while the file loads). Such a function rules the owner
out only for a test that no fixture, hook or `conftest.py` replaces a name
around and that has no workspace object to hand it: the test's file imports
nothing but that name, pytest, `unittest` and self-contained standard library
modules, and the test asks for no project fixture (`quote(Order(5))` runs the
owner when `quote` reads `order.total` and that property calls it). A facade
or package re-export, an unresolved or third-party source, a source the owner's
path could also be spelled as under an import root the adapter cannot see, an
ambiguous src-layout name, a test with no import of the name, a star import, and
a test in the owner's own file keep the name-based relation.
Only top-level free functions are gated, and only top-level imports are read: a
same-named wrapper that delegates to the owner, or an import under `try`/`if`,
is not modeled, so such a test can read as unrelated.
The same evidence gates a method owner in a diff check (#22526): a test that
writes `.name` only on imported modules, each naming a workspace file that
defines a top-level function `name` (`core_schema.bytes_schema(..)` beside a
method `Generator.bytes_schema`), is not related to the method. Any other
receiver in the test, a module that does not define the function, a module whose
code reads an attribute of that name (`def encode(x): return
Encoder().encode(x)`, which runs the method), a receiver
the test binds again, and the owner's own module keep the relation. Repository
scans do not apply this gate.

A package whose `__init__.py` re-exports a top-level function or class under
its own name is also an import path of that owner: `from .time import
naturaldelta` in `src/humanize/__init__.py` lets `import humanize` +
`humanize.naturaldelta(...)` and `from humanize import naturaldelta` relate to
`src/humanize/time.py::naturaldelta`, and `from .more import *` lets
`import more_itertools as mi` + `mi.one(...)` relate to
`more_itertools/more.py::one`. The re-export is followed only from
`__init__.py` module imports whose source module is the owner's module (or an
earlier re-exporting package), for at most three packages. A renamed
re-export (`from .time import naturaldelta as delta`) is not followed. A star re-export
never carries a `_private` name, and when the source module binds `__all__`
at top level the name must be listed in it; any other binding of `__all__`
(an import, `del`, a loop target, a binding inside a conditional block, or a
value other than a literal list or tuple of strings or a `+=` of one) fails
closed, and a mention of `__all__` in a comment or docstring is not a binding.
In diff mode a plain module that imports the function or class by name at its
top level is an import path of it too (#21329): `from .writer import Writer` in
`app/http.py` lets `from app import http` + `http.Writer(...)`,
`import app.http` and `from app.http import Writer` name
`app/writer.py::Writer`. The rules above apply, and more. A star import, an
import inside a function and a module that may write to its own namespace
(`globals()`, `locals()`, `setattr`) are not followed. Nor is a name the
owner's file binds more than once, nor a module whose package `__init__.py`
binds the module's own name to something else, assigns to its attributes
(`http.Writer = Fake`), writes to `sys.modules` or has a star import. Nor is a
name that some module writes on another object (`api.total = fake`, or a string
beside `setattr`). Test
files are never followed. For packages and modules alike, a `:=`, a `case`
capture or a `global` declaration of the name counts as another binding, and
an alias that two imports of the test bind to different things names neither.
When the initializer also binds the name to something else (a second import
under that name, a star import from another module that defines it, its own
definition, an assignment, `del`, a loop or `with` target, or any binding
inside a conditional block), the re-export is not followed, because the
reader does not order bindings. An unreadable or unparsable initializer
re-exports nothing.
A plain module beside `src/` or at the repository root can shadow a package
that re-exports the owner. In that case neither `from core import price` nor
`import core` followed by `core.price(...)` establishes owner identity (#13988).
Even when another call relates the test to the owner, a shadowed receiver
cannot supply the changed boundary input.

For the bare call `price(...)`, shadowing alone preserves the weak name
relation. When the root `core.py` itself defines `price` and no other import
reaches `src/core/impl.py`, the exact rival definition removes that relation
under #8759. The owner in `src/core.py` keeps the weak relation in the same
situation because `core` is also its own module name and either file can load
first on `sys.path`.
Module owners are never re-exported. A method is not re-exported either, but
its class is (#15967): a method of a top-level class the file defines exactly
once, and binds nowhere else except as `Name = wrap(Name)`, carries that
class's re-exporting packages, so `from pkg import Manager`
or `import pkg` / `pkg.Manager(...)` binds a receiver to the owner's class the
way `from pkg.manager import Manager` does. Only a plain `import` names a
package as a receiver: `from parent import pkg` binds whatever
`parent/__init__.py` put under the name. A rival project's package of the
same name makes the class exporter as ambiguous as a function's (#13786). A class imported under the same
name from any other source (another module, a package that binds a different
class under the name, an unresolved module) is not the owner's class: a
method call on its instance stays a name-level relation and reads no stronger
than `weakly_exposed`. The test must still call the owner's own name through
the package, so a test that only calls a sibling name from the same package
stays unrelated, and a test that binds a local named like the package alias
(a parameter, fixture or assignment) calls that local, not the package. Diff
mode and repo mode apply the same rule.
A package import also reaches a free-function owner through the remaining
submodule path (#4560): `import click` binds `click`, so
`click.utils._expand_args(...)` calls `src/click/utils.py::_expand_args`, and
`from click import _internal` reaches `_internal.utils.f(...)`. The receiver
must spell the owner's full dotted module path below the imported module; a
different submodule (`click.other.f(`) or a local shadowing the alias does not
match. An import of the owner's own module path reaches it the same way, which
covers an owner in a package `__init__.py` (`from dateutil import zoneinfo`
then `zoneinfo.get_zonefile_instance(...)`), whose file stem never matches.
Test-name and fixture-name proximity may provide a suggested repair location,
but these links must be marked uncertain, must keep weak reachability, and must
not promote unrelated assertions to strong revealability.

A top-level helper function that no test calls itself is related, with the
weak `helper_owner_call` relation, to a test that calls a same-module caller of
it (`Version.__init__` reaching `_validate_epoch`), following bare-name calls
for at most twelve hops in the helper's file and at most 64 callers over
every hop, nearest first; each caller is followed once, so mutually recursive
callers end the walk (#18927: tomli's tests call `loads`, four calls above
`parse_inline_table`). A call through a local alias the caller's own scope
binds to the helper's name (`parse_escapes = parse_basic_str_escape`, then
`parse_escapes(src, pos)`) is followed like a bare call; branches are not
read, so each name bound to the alias counts, and a parameter or a name the
scope binds itself is no helper (#19035). A call whose alias name a `lambda`
parameter or a comprehension target takes is no call of the helper (#21313).
A helper whose name its module shows
bound again (`helper = other`, a second `def`, a `global` declaration) has no
such relation. A file whose bindings cannot be listed, because it has a star
import or spells `setattr`, `__dict__`, `eval` or `sys.modules` somewhere, is no
evidence of that, so its helpers relate as usual (#21238); route credit and
the inputs a pure forwarder passes on still need every binding known. A function nested in a helper that calls it relates
to the tests that reach that helper (#21240). The relation is uncertain,
carries no graded oracle, and never reaches `exposed`, however exact the test's
assertion on the entry point is. In a `weakly_exposed`
finding the row still shows its test's family-selected assertion and kind,
with `oracle_strength: unknown` and miss `observation_unconfirmed`, and the
evidence names the functions between the caller and the helper
(`slugify calls _truncate through _modern`, #17855).
When a related test reaches the changed function this way and none calls it, the
finding is `static_unknown` with the limit `python_transitive_reach_unresolved`: ripr
does not evaluate what a caller does with the changed value, so it names the
callers and claims no gap (#21313). Its rows show the same assertions. Tests that never run keep their own
findings. So do tests that all open by replacing the function with a stand-in
(`monkeypatch.setattr("m.f", ...)` or `patch("m.f", ...).start()`). A patch in a
decorator, in a `with` block or by object and name is not read as a replacement of the
function, so such a test gets this limit.
A changed `return` or `raise` line that holds a fixed text can still read
`exposed` through such a chain, because the text itself shows where the value
came from (#21345, #21431). So can a line of `message = "..."` when the next
statement of the same block returns or raises that name. A test must require it in a check that always runs:
`==`, `"text" in value`, `pytest.raises(..., match="text")`, or `assertEqual`,
`assertIn` and `assertRaisesRegex` of a class whose only base is
`unittest.TestCase`. `pytest` and `TestCase` must be the plain imports. A
pattern may not hold a choice, an optional or repeated part, a class or a flag
unless it is one `re.escape(...)`. The text stands on the expected side only:
written there, or in the literal `parametrize` cells of one argument that the
test names only there. The text is
one run of three or more words outside `{...}` fields, without `%`, and not one
of the messages of the interpreter, `argparse` or click. It must stand nowhere else. No other string
of the workspace outside the test functions may hold it, or hold two or more
of its words that a template could complete. Nor may its letters stand
anywhere else in the code, as a name, a comment or in another case. The test's other strings may not
spell it. An edit that only moves the text, changes its case or punctuation, or
extends it is not read this way. Nor is a test file or `conftest.py` that names
a runtime skip outside its other tests. When a class of the workspace defines
`__eq__` or `__contains__`, the compared value must be a `str(...)` call or the
output of a run (`.out`, `.err`, `.output`, `.stdout`, `.stderr`, `.text`). The
test's file must import from the package that holds the changed file, or one of
its tests must reach the function: a test of a command line calls no function
by name. A test that replaces names (`monkeypatch.setattr`, `mock.patch`) is
read too, with such a compared value: no replacement holds the text, so none
can have supplied it, unless a file of the workspace tells a mock what `==` or
`in` answers. An added `raise X(` or `return x(` with only such a text on its
next lines is one finding with the text's verdict; with a second argument its
lines keep their own findings. A file that is
not Python and holds the text in or below the folder of the test or of the
changed file refuses the reading too, and so does a data file or template
(JSON, YAML, TOML, INI, CSV, text, XML, HTML, gettext) anywhere else in the
project, `docs` and build folders apart. A test that reads a file (`open`,
`read_text`, `read_bytes`, `readlines`), itself or through a name of its file
or a `conftest.py` that it uses, is refused as well: it may check a document. Texts from installed packages are not
checked, nor is code that rewrites the new text back into the old one.
When either bound stops the walk with a
caller left unfollowed and no test relates to the helper or to a followed
caller, the finding is `static_unknown` with the limit
`python_transitive_reach_unresolved` rather than `no_static_path`: a test may
call the unfollowed caller. Its reach stage reads `unknown`, with a summary
that says test reach is not established, rather than `no` with "0 related
Python test(s)"; the same holds when the unfollowed caller is a method
(#19639). A chain followed to its end with no test on it
stays `no_static_path`. A test the deeper walk relates also counts as a
path to the owner for the call-variant and constant-arithmetic rules, which
then leave an `exposed` reading earned by a direct test's oracle in place
rather than withdrawing it; a walk a bound stopped, or more cross-module
callers than are followed, counts the same way, while a related test that
provably never runs (such as one under an unconditional skip) does not. A caller whose name its
module binds more than once (a second `def`, a later assignment) is not
followed further, since a call of that name may run the replacement; that
names no limit, and it also counts as a path for those two rules. The 64-caller bound takes callers in hop order and,
within a hop, in file order, so a helper with more direct callers than that
loses the tests of the rest. Of the edges, a duplicate helper name, a
parameter or local rebinding of the name, an attribute call, and comment or
string text make no edge, nor does a caller wrapped by any decorator
(including one whose name cannot be read, or a call form such as
`@property(x)`) other than a bare `classmethod`, `staticmethod` or
`property`, alone or combined, except that a top-level `click.command` or
`click.group` function (decorated only by those and `click.option` /
`click.argument`, with `import click` in its module) is a caller as well, since
its decorators build a command that runs the body; an `async def` caller is
allowed (#4568, #9226). An imported `functools` memoization decorator
(bare `cache` / `lru_cache`, or `functools.`-qualified with an explicit
`import functools` that is not rebound, on a module-level non-nested
function only; `@lru_cache(maxsize=<int|None>, typed=<bool>)` and the
positional `@lru_cache(<int|None>[, <bool>])` keep it, keyed on the imported
`functools` member rather than the alias spelling) and a bare module-level
wrapper defined once in the same file that forwards the call unchanged (the `forwarding_decorator` reading:
`def logged(fn)` returning an `inner(*args, **kwargs)` that does
`return fn(*args, **kwargs)`) run the decorated function, so such a caller is
followed too. A decorator that replaces the function, rewrites its arguments,
comes from another module or is unreadable is not followed and grants no reach,
and so are any `@cache(...)` call, an unknown `lru_cache` keyword, a
non-literal `maxsize`, extra positionals, and a memoized method or nested def
(these may pass a callable or be shadowed by a class-scope or parameter
binding);
when no test relates to the helper and a test calls such a decorated same-file
caller of it (through followable callers, within the helper-caller depth), the finding names
a `decorator_indirection` limit instead of `no_static_path` (#19076).
A method of the helper's file that calls it is also reached through the
protocol dunders of its own class that call the method through `self.`
(`Version(1) < Version(2)` runs `__lt__`, which calls `self.compare`, which
calls `_cmp`; #17472). Whether a test exercises such a dunder follows the
module-helper dunder rule (RIPR-SPEC-0201 example 7), these callers are
scanned after every direct caller, and the relation stays the weak, uncertain
`helper_owner_call` with no oracle.
A method is related the same way through a top-level function of its module
that calls it on an attribute of a typed receiver (#19633): `out.flags.is_(...)`
where the parameter is annotated `out: Output` (or the function binds `out`
once, in a statement of its own body, to `Output(...)`), and `Output.__init__`
assigns `self.flags = Flags()` directly. The tests that reach that function,
itself or through the caller walk above it, get the weak `helper_owner_call`
relation to `Flags.is_`; it carries no graded oracle and never reaches
`exposed`. The walk above the function is the one a function owner gets,
unchanged: the same two bounds and limit, a caller in another module read as
`cross_module_caller_call`. A method that bare-calls the function is not
taken as a caller; it is left unfollowed like the method callers below.

Files that ripr writes itself do not count (#23148): its cache quotes the changed
line, and stands beside a module at the top of the project. There, `target`,
`build`, `dist`, `venv`, `node_modules`, `site-packages` and `docs` directly in
the project folder are left out as in the search of the whole project.

Every condition withholds. The receiver is a positional or keyword-only
parameter annotated with the class's bare name, quoted or not, and bound
nowhere else in the function; or a local with exactly one binding in the
function, a direct statement `out = Output(...)`, where neither a parameter
nor another binding of the function is named `Output`. A lambda parameter or
comprehension target of the receiver's name drops it, and so does a walrus in
a lambda's default or a `nonlocal` or `global` declaration of it anywhere in
the function. A local receiver counts only for calls written after the
statement that constructs it, and a call written in a lambda body or a
generator expression is not counted. In a method, an
annotation whose name the enclosing class body binds is not read, and `self`
is a receiver of its own class only to find the method callers named below.
Both classes are top-level, defined once, and written without bases, keywords,
decorators or an attribute hook (`__new__`, `__getattr__`, `__getattribute__`,
`__setattr__`); no class of the module names the receiver's class as a base,
and no assignment binds it directly to a second name (`Base = Output`, alone
or as an element of a tuple or list).
`Output` has a single undecorated `__init__`, with no store of an attribute
named `__init__` in the module, that does not rebind its first
parameter or bind the name `Flags`, and the assignment is a statement of its
body, not one under a condition. The class body binds no `flags` of its own,
and nothing in the module stores an attribute named `flags` a second time, on
any receiver, or stores one named like the method. The method is a single
undecorated `def` in its class body, and the call is in the function's own
scope. A module that names `setattr`, `delattr`, `vars`, `__setattr__`,
`__delattr__`, `__dict__` or `__class__`, or whose bindings cannot be
enumerated, yields no such edge.

A method the function calls on an object it builds in place relates the same
way (#21667): `return Parser().run(text)`. `Parser` is a class of the module
under the conditions above, or a class name imported once, that no parameter,
binding or nested scope of the function names again.
So does a method called on an object the module binds once: `_p = Parser()` as
a plain assignment of the module's own body, then `return _p.run(text)`. The
name is bound nowhere else in the module, under no `global` declaration, and no
parameter, binding or nested scope of the function names it again.
A function owner that such a method calls in its own scope relates to the tests
of the same callers: `parse` returns `Parser().run(text)`, and `run` calls
`convert(text)`. The evidence names the method between them, and the relation
stays the weak `helper_owner_call`. The method itself makes the call to the
owner, or to functions of the module that lead to it; a method that gets there
through `self.` is not followed for a call, nor is a second object built on the
way.

A method that makes the call is not taken as a caller, since a test's
`x.method(...)` is matched on the method name alone. The call site is still
known, so it counts as an unfollowed path for the call-variant and
constant-arithmetic rules, and a method with no related test reads
`static_unknown` with `python_transitive_reach_unresolved`, the evidence
naming the method, instead of `no_static_path`. Not seen: a subclass or an
attribute store in another module, a class that reaches a base list through
an expression (`type(...)`, a conditional, a container, a default argument),
and a call inside a nested function or an `async` method, which stays a silent
`no_static_path`.

A method of a class written inside another class is reached through the outer
class (#20581). `self.Parser.parse(...)`, `cls.Parser.parse(...)`,
`Spec.Parser.parse(...)`, `Parser().parse(...)` on either spelling, and the
same call on a local bound once to `self.Parser` or `self.Parser()` make an
edge from the outer method to the nested one, when the outer class or its
single same-file base chain defines `Parser` and nothing assigns that name. A
test gets the weak `helper_owner_call` relation to the nested method when it
constructs the outer class and `__init__` leads there, or when it calls an
outer method that does. Calls between methods of each class are followed. The
relation carries no oracle and never reaches `exposed`. An outer method the
test does not call makes no relation, and neither does a test that replaces
the nested class or a method on the way. A test under a conditional skip is
left out when another test that runs has the relation.

A test is also related with the weak `helper_owner_call` relation when its
body bare-calls a same-file value helper whose own body calls the owner by the
direct-call rules, read with the helper's module imports, where a
helper-local import replaces the module's import of the same name and a
test-local import never applies, and with the helper's parameters standing
where a test's fixtures do
(`def parse(text): from pkg import parse_lines; return parse_lines(text)`,
#15350). The helper must be a module-level, undecorated, synchronous `def` not
named `test*`, the only binding of its name in the file, with a straight-line
body (imports, assignments and expression statements) ending in
`return <value>`, and no `yield`, `lambda` or `:=` spelled anywhere in its
body. A helper whose parameter or assignment target rebinds the owner's name,
or the alias the owner or its module is imported as, does not relate. A
test whose own import binds the owner's name to another workspace module still
relates through a helper that imports the owner itself; a test that binds the
helper's name itself (a fixture parameter or a local) does not reach it. The relation carries no
oracle, so such a test turns a `no_static_path` reading weak, never `exposed`.
Such a test does not hide the rows of tests that reach the owner through a
same-module or cross-module caller; a test both reach keeps one row. Because a
value-helper test reaches the owner from its own file, its row also keeps the
reading weak where cross-module callers alone would read the edit as unresolved.
The same weak relation holds for a value helper the test's own class defines
as a method and the test body calls as `self.<name>(...)`
(`def get_params(self, *argv): return parse_args(list(argv))`, #18924). The
method follows the module-helper rules read on the class body (undecorated,
synchronous, not named `test*`, the only binding of its name in the class
body, the same straight-line body) with `self` as its first parameter and
never rebound, and a body that calls no method on `self`; its class is a
module-level, undecorated class without class keywords whose name the module
binds once and that no other class in the file lists as a base. The helper
does not relate when the file writes an attribute of its name
(`self.get_params = ...`, `TestCli.get_params = ...`, an augmented, annotated
or tuple-target write), ends a string with its name (a `setattr` or patch
target) or passes it as a keyword (`patch.multiple(TestCli, get_params=...)`),
when the test's text may rebind `self` after its receiver parameter (a tuple
or loop target, a nested `def` or a `lambda` parameter), or when the test is
defined in another class, a subclass included. A name assembled at run time,
a write from another file and a `__getattribute__` hook are not seen. A test
method may be `async def`; the helper stays synchronous.
For both helper kinds (#19530), read on the parsed file: a helper call inside
the body of a `lambda` that nothing in the test invokes
(`queue.submit(lambda: run(1))`) is not a call of the helper. A lambda is
invoked when it is called on the spot or handed to a `raises` or `warns`
checker (`self.assertRaises(ValueError, lambda: run(1))`), `sorted`, `sort`,
`max`, `min` or `reduce`; a call in a lambda's parameter default runs where
the lambda is built. Code that does not run on a call of the helper is not
read for the owner call: a generator expression nothing consumes
(`return (total(n) for n in values)`), where a generator is consumed when it
is an argument of a call, and the name of a method called on a literal
(`{"key": 1}.get("key")`), which is never a workspace method. `iter`, `map`,
`filter`, `zip`, `enumerate` and `reversed` are lazy: they consume a
generator, and `map` and `filter` apply a lambda, only when their own result
is an argument of another call (`list(map(...))`). A generator bound to a
name and consumed later reads as unconsumed, and so does its eagerly
evaluated first iterable; a generator or a lazy builtin that is starred,
unpacked or the iterable of a `for` statement or of a list, set or dict
comprehension is consumed (`for v in map(lambda n: run(n), cases)`). A lambda handed to any other
callee (`Thread(target=...)`, `executor.submit`) reads as not invoked. A
name, a call result or a subscript as a method's receiver keeps the
attribute-name reading. A test whose definition is nested or repeated keeps
the text reading alone.
A top-level helper function that no test calls itself is related, with the
weak `route_helper_call` relation, to a test that requests a route whose
handler directly calls the helper (#14150). The handler must be a top-level
function whose every decorator is a static route decorator, the only binding
of its name in its file, and the route must be unambiguous: another route that
can answer the same request (same verb and a matching path, or a framework
default path) makes no edge, because registration order is not read. The
handler must call the helper directly, under the name its own module binds the
helper to: the bare name in the helper's file, or an exact
`from <helper module> import <name>` elsewhere. A call in a parameter default
does not count, because Python evaluates it when the module is defined, not
per request. A call inside a nested
`def` block, `async def` block, `class` body or `lambda` body does not count
either, nor does one in the element, targets, conditions or later iterables
of a generator expression, because it runs only if the handler calls or
iterates that scope. What runs while the handler runs does count, among them a
decorator, a default or an annotation of a nested definition and the first
iterable of a generator expression. The handler's own scope is read from the
parse the adapter already made, with each deferred part removed by its parsed
extent, so the spelling and the indentation of a line do not matter. A name
the handler's own scope binds, such as a nested `def` with the helper's name,
an annotated or tuple assignment, a `match` capture or a walrus, is not read
as the helper; a comprehension's target and a `global` declaration bind
nothing in that scope, so they do not hide it there. A `global` declaration
of the helper's name still withholds the relation by the module-level
rule, because the declaring function may rebind the name. A helper the
handler calls
itself is still related when a nested function sits beside the call, and
the handler's own scope alone decides the route relation: a decorator of
a nested definition, or a comprehension target that shares the helper's
name, keeps the helper out of the textual list of a handler's callees
without keeping it out of the handler's own scope, so a test that
requests the route is related and a test that calls the handler itself
keeps the reading of that textual list. The
relation is uncertain, carries no graded oracle, and never reaches `exposed`. For a
route that
another route can answer as well it is withheld, and so is a generic caller
relation that rests on that request alone, whether the handler shares the
helper's module or not; a test that calls the handler itself keeps its
relation.
On an explicit live diff, a literal standard-library
`runpy.run_module("package.module", run_name="__main__")` test can supply
the weak `run_module_as_main` relation on the resolved module's final
`__name__ == "__main__"` guard and its sole direct call. The reader admits
a direct test statement and the standard stdout-capture witness. The relation
supplies reach only. An ordinary import, unresolved runner, dynamic module or
other run name supplies no such relation (#17248). Module docstrings and other
standalone string-literal statements before the entry guard do not count as
header effects, and the literal module name resolves through the same admitted
import-root spellings as other Python identity (`probe.entry` under a `src/`
layout, not only at the repository root) (#19518).

A Django view is related, with the weak `django_view_request` relation, to a
test whose client requests a URL that leads to it (#22527,
`django_routes.rs`). The table is read from the one module that every
`ROOT_URLCONF = "..."` of the workspace names: its `urlpatterns`, built from
`path(...)` with a literal route and `include(...)` of a workspace module or a
list. A request is `get`, `post`, `put`, `patch`, `delete`, `head` or `options`
on `self.client`, on pytest-django's `client` or `admin_client`, or on a name or
`self` attribute bound once to Django's `Client(...)` or REST framework's
`APIClient(...)`. Its path is a literal, a formatted string, `reverse(...)` of a
literal name, or a local or `self` attribute that holds one of these and is
assigned once.
Routes are tried in Django's order. The first that can answer must be read in
full, view included; an entry that is not read and could answer first (`re_path`,
an `include` from outside the workspace, a computed route, a list changed under
an `if`) leaves the request unrelated. A formatted value stands for one path
segment without a slash, and a plain variable in it may also equal a fixed word
of another route, which makes the request ambiguous. A name must lead every
route of that name to one view. A test file that mentions `ROOT_URLCONF` or
`urlconf` is not read. The relation carries no oracle and never reaches
`exposed`: the finding lists the test and reads `static_unknown`, with
`missing_import_graph` when no other limit applies, because the response is not
compared with the change.
A request also spells the method of a class view (`self.client.get(...)` spells
`get`). It is no call of that method (#22567) when every call of the name in the
test is a request whose outcome is known: it leads to the view, which gives the
relation above, or to another view or no route. The other view must not be able
to run the method: its class and bases are read, down to classes of `django` or
`rest_framework`, and do not include the method's class, and its code neither
mentions `as_view` nor calls a method named like a request verb, apart from
`super()` and the data of `request`. Nor may other production code name the
method's class, or a subclass of it, outside `path(...)`, `re_path(...)`,
`super(...)` and imports: a middleware or a `handler404` that builds the view
keeps the older relation. A request with `follow=` or `**options`, an
unread URL, or a call of the name on any other object keeps the older relation
by name.

A top-level `click.command` or `click.group` function that no test calls is
related, with the weak `cli_runner_invoke` relation, to a test that passes it
as the first argument of `<runner>.invoke(` (`runner.invoke(hello, [...])`),
and, through the `helper_owner_call` hops above, so are the helpers it calls
(#9226). The test must name the command through the provenance-checked import
that every direct call uses; `<runner>` must be a local assigned exactly once
to `CliRunner(...)` imported from `click.testing` or `typer.testing`, or a
literal `CliRunner()` fixture that nothing else rewrites. A different module's
`CliRunner`, a non-first argument, an attribute of the command, a rebound or
parameter-shadowed name, a fixture with arguments or extra statements, an
undecorated function make no edge. The relation is uncertain, carries no
oracle and never reaches `exposed`: the command's output is not credited, and a
helper reached through the command is reach-only too (the invoke may never run
the body, e.g. `--help`). `import click as c` is recognised when it is the
module's only binding of stdlib `click` and the alias is not rebound from
another module; `from click import command` is not recognised.
A group subcommand gets the same weak relation by name (#9226): a top-level
synchronous function bound once and decorated by one `@<group>.command`
registration (plus `click.option` / `click.argument` only) is reached by a test
that passes the group, through the same provenance-checked import, as the first
argument of `<runner>.invoke(` with a literal argument list (positional or
`args=`) whose first element is the subcommand's name. The group must be a
top-level function bound once in the same file, decorated only by `click.group`
(without `cls=`), `click.option` and `click.argument`, with `import click` or a single provenance-checked `import click as <alias>` as
the file's only binding of stdlib `click`. The name is a string literal given to the
registration (positionally or as `name=`), or the function's own name lowered
with `_` as `-`; a function name ending `_command`, `_cmd`, `_group` or `_grp`
is refused, since click versions differ on stripping it. Every registration on
the group must be readable and distinct, the text `<group>.command` /
`<group>.group` must appear only as those decorators, and the file must not
spell `add_command` or `.commands`. A name after an option, a command-line
string, a name built at run time, an option on the registration other than
`name`, `help`, `short_help`, `epilog`, `hidden`, `deprecated` or
`no_args_is_help`, and a helper the subcommand calls make no edge. The
subcommand's `decorator_indirection` limit is lifted only while such a test
exists; with none, the owner keeps the limit.
An owner left `no_static_path` while a test that imports its module (or a
package above it) calls `.invoke(` on a recognised fresh `CliRunner` keeps its
class but replaces the generic "ripr found no Python test that references" line with one
naming that test and saying ripr does not follow into command internals, and
withdraws the add-a-test next step (#11069). No recognised invoke, no change.
A test of another project in the repository, one whose nearest directory with a
project file does not hold the changed file, is not named (#23116).

A changed module-level statement with no related test reads `static_unknown`
with `missing_import_graph`, not `no_static_path`, when a test that runs uses
a name from that module (#20580). The name may come from the module itself or
from a package whose `__init__.py` imports it, through at most three
packages, by name, by alias or by `*`. The limit names the test and the name. It adds no related
test and no oracle, so it never reaches `weakly_exposed` or `exposed`. A test
that only imports the package, uses a name `__init__.py` defines itself, or
binds the name again keeps `no_static_path`.

Known limits, all weak-only: a module-level rebinding such as
`helper = wrap(helper)` is not detected, and a call inside a nested `def` or
lambda counts as an edge of the enclosing owner.

The call-site lexer behind direct bare owner calls and same-module helper
edges hides comment, string and docstring text. A backslash continues an
ordinary string over a line break, including CRLF. A quoted `"""` on that
continuation line opens nothing and a call there stays hidden (#8787).

The lexer reads replacement fields in both single- and triple-quoted
f-strings (`f`, `F`, `rf`, `fr`, any case), including on the opening line.
For example, `f"{helper(1)}"` calls `helper`. Plain literal text, doubled
braces and nested string text do not make a call. A backslash before a
brace leaves the brace active. A field's top-level `:` introduces literal
format text, including quote fill characters. Only a nested field in that
text runs code, as in `f"{x:'>{helper(1)}}"` (#9230).

Within field expressions, a comment ends at the newline. Braces and quotes
in the comment cannot close the field. The lexer skips a complete nested
triple-quoted literal even when its delimiter matches the outer triple
quotes, and reads nested f-string fields up to four levels deep. An
incomplete field, an unpaired nested literal, deeper nesting or reusing
the outer single quote delimiter in a field hides the remaining text.
Some Python 3.12 spellings are rejected before test extraction. Visibility
in the lexer alone does not establish that the parser admits a test.

A pytest test that names a module-level `@pytest.fixture` function (in its own
module or a `conftest.py` up its directory chain, nearest wins) as a parameter
is related, with the weak `fixture_owner_call` relation, when that fixture's
body calls the owner by the rules a test body uses (#4563). One hop only; a
renamed fixture (`name=`) and a test that rebinds the parameter name make no
edge, nor does a parameter that a pytest `parametrize` names as an argname,
read syntactically (variable argvalues, `pytest.param(marks=...)` and
unreadable `indirect` values still count) unless `indirect=` is the literal
`True` or a literal list naming it, directly or through one never-rebound
module `NAME = <value>` binding (#10685). The mark, its argnames and its
`indirect` are read through imports and module names as RIPR-SPEC-0238 L8
describes. A class-level `parametrize` (on the test's
class or a local ancestor) counts the same way. When a file defines the same
fixture name twice the last definition wins, and the analyzer attaches at most
eight fixture definitions to one test (an implementation limit, not a pytest
rule). A later ordinary `def` of the same name replaces the fixture and
is not attached. Not covered: module-level or class-body
`pytestmark = pytest.mark.parametrize(...)`, aliased or bare parametrize forms (`import pytest as pt`, `from pytest.mark
import parametrize`), fixtures defined inside a class, `mock` or rebinding
inside the fixture body, parameters with defaults or supplied by `@patch`,
`autouse` fixtures and fixtures of fixtures. The relation is uncertain,
carries no graded oracle, and never reaches `exposed`.

A Python test is related to an owner only when the test references the owner.
Same-stem file, test-name, and fixture-name proximity only rank a test that
already references the owner without a recognized call shape; they never
relate a test that only exercises a sibling owner in the same module, so a new
owner that no test references reads `no_static_path`. A reference is outside
comments, strings, and docstrings:

- function or class owner: the bare owner name (`handler = loyalty_price`),
  unless the test binds a local of that name (a parameter or fixture, an
  assignment, a walrus `:=`, a `for` loop target, an `as` target, a nested
  `def` or `class`) or the name is a keyword-argument or
  assignment target; a renamed import local
  (`from pricing import loyalty_price as lp`, then `lp`) whose source module is
  the owner module; or a module-qualified member through an import of the
  owner module (`import pricing` then `pricing.loyalty_price`, or
  `import pricing as p` then `p.loyalty_price`);
- method or class-method owner: an attribute reference `.name`, consistent
  with the direct rule that relates any `.name(` call for these owners. A
  store or delete target is not a reference: `Version.bump =
  staticmethod(...)`, `obj.bump += 1` and `del Version.bump` replace or
  remove the attribute without running the method, so a test whose only
  mention is such a target gets no name-proximity relation. Only the
  statement's first target is read this way; the right-hand side
  (`a.bump = b.bump`) and a later tuple or chain target still count,
  as does a store or delete through the attribute's value
  (`del a.bump.cache`) (#19506). A
  `.name(` call does not relate the test when every such call in it runs on
  an instance of a plain class the test module defines with its own `name`
  (`FakeClient().get("/")`, or `client = FakeClient()` assigned once then
  `client.get(...)`; #17644). A plain class is defined once at module level
  with no decorators, keywords or base other than `object`, and the module
  does not also import, assign or redefine its name, including through
  unpacking. A local must hold the construction as its entire assigned
  value. A parameter that shadows the class name or a fixture defined in
  another file cannot establish that receiver. A method decorator other
  than an unshadowed builtin `staticmethod` or `classmethod`, a replacement
  binding in the class body, or an instance assignment such
  as `self.get = impl` or `self.__class__ = kind`, or a write into
  `self.__dict__`, keeps the call (#18755, #19233). The same applies
  when a method body, including a match guard, names an import, a
  module-level function or a module-level assigned name, or calls anything
  beyond an inert builtin or a module class that defines no method. A
  parameter default is read as the body is, and a parameter or local that
  takes a builtin's name is not that builtin. The call is also kept when the
  class body assigns `__new__`, `__init__` or `__getattribute__`, when other
  code in the test module writes the method on any object
  (`client.get = ...`, `monkeypatch.setattr(FakeClient, "get", ...)`,
  `@patch.object(FakeClient, "get")`) or through a name it does not spell,
  and when the test body binds the class name or the local again in any form.
  A star import or any unresolved receiver also keeps the call.
- dunder method owner (`__init__`, `__eq__`, `__setitem__`, ...): only a
  reference to its class. Every class defines the same dunder names, so a
  test-local `def __init__` or `super().__init__(...)` in a helper class is
  not a reference. Constructing the class (`Class(...)`, a renamed import, or
  `module.Class(...)`) relates `__init__`, `__new__`, and `__post_init__` as
  `constructor_call`, an oracle-eligible relation; for any other dunder it
  relates as `dunder_protocol`, which stays uncertain because syntax cannot
  bind `obj[key] = value` or `a == b` to the constructed instance. A call on
  the class of a non-dunder method its body defines (`Parts.parse("1.2.3")[1]`,
  an alternate constructor; the class spelled as above) relates these other
  dunders as `dunder_protocol` too, so a file-name match does not grade the
  edit as a gap that advises the direct call the test already makes. The call
  is not checked to return an instance (accepted: the relation only withdraws
  a gap), so for a dunder whose syntax the reader models (the list below) the
  test body must also use that syntax somewhere; `assert Parts.sep() == "."`
  keeps the name heuristics for `__getitem__`. An inherited method and a class
  attribute that is not a method keep the name heuristics as well, and a class
  name that is rebound or imported from another module is no reference at all
  (#17859). A
  non-dunder helper that only a same-class dunder reaches through `self.` /
  `cls.` (at most five hops, keyed by file and class so name-mangled helpers
  never cross classes) reads `static_unknown` (`dynamic_dispatch`) only when a
  test both references the helper's class through an import of its module and
  uses the protocol syntax of one of the reaching dunders somewhere in its body
  (subscript, `in`, `len(`, `iter(`, `for ... in`, `next(`, `with`, `==` /
  `!=`, `hash(`, `str(`). The syntax is not tied to an instance of the class
  (accepted: the limit only withdraws a confident claim). Constructor and
  finalizer dunders (`__init__`, `__new__`, `__post_init__`,
  `__init_subclass__`, `__del__`) never start the reach; a test that only
  constructs the class, or a dunder without a syntactic protocol, keeps
  `no_static_path`, and the reach never earns an oracle or `exposed`
  (RIPR-SPEC-0201, #13776). The one
  exception is a builtin protocol entry applied to a sole argument bound to the
  owner class (`reversed(Class(0))` for `__reversed__`, likewise `len`, `bool`,
  `iter`, `next`, `hash`, `str`, `repr`): it relates as `protocol_entry_call`,
  an oracle-eligible relation, and only when an assertion takes the entry as an
  asserted operand (an unasserted entry elsewhere in the body does not relate).
  The entry, the `list`/`tuple` wrapper and the receiver must keep their
  bindings: a builtin shadowed by an import, a module or test-local binding
  (including tuple and annotated targets), or a receiver rebound by a chained,
  bracketed (spaced or nested too: `( r), x = ...`, `((r), x) = ...`,
  `for ((r), x) in ...`; #9178; non-adjacent targets
  `(x, (r)) = ...`, `[a, [r]] = ...`, outer/chained targets and inline
  loop/with header targets too; #9531), loop, `with`, walrus or augmented target
  (`(r) += ...` and `(r): list = ...` included), or not the whole bound value,
  is not credited, as is an augmented assignment after a header or `;`
  (`if c: r += 1`), an `import r`, `nonlocal r`, `global r`, `del r` or `type r = ...`, and any `case` pattern line that
  mentions the name other than as a dotted value or class pattern (`case (r):`,
  `case {"k": r}:`, `case Foo(x=r):`; a guard read such as `case x if r:` is
  demoted too, a deliberate miss). Within one
  bracketed target, a comment, a backslash continuation or a run of blanks
  before the name, its closing bracket or the `=` / `in` / `as` after it, and
  a run of blanks after `for`, `as`, `def` or `class`, do not hide the rebind.
  A `for` or `as` inside a string or after a `#` comment is text, so
  `assert "for" and ((r)) in [r]` stays a credited read. Loop-keyword masking
  retains earlier lines for multiline literals while searching only the current
  line; an unterminated literal supplies no parsed test or protocol-entry credit.
  The shared budgeted parser and scope-binding collector also read complete
  multiline tuple/list targets, split compound headers and assignments in their
  inline suites, multiline loop/with targets, and multiline case captures
  (#9992). The constructor assignment counts once; another target binding the
  same local withholds credit. Tuple RHS values, call arguments, subscript
  indices and dotted/class pattern reads do not bind the local. The parsed collector
  does not enter nested function or class suites for outer-scope case captures.
  Existing textual guards retain their conservative boundaries: a dict key at
  the start of a continuation line (`{\n (r): 1\n}`) can read as an annotated
  target and withhold credit (a miss), and a same-line case guard read can
  withhold credit too. A `:` ends a textual target position only when it closes
  a compound-statement header whose brackets balance outside string literals
  (single, double and tripled quotes, escaped quotes) and comments. Malformed
  or unsupported source cannot obtain parsed test credit; the fallback does
  not invent a suite to repair an incomplete header. Extra, keyword, starred
  or trailing-comma
  arguments are not the entry and fall back to `dunder_protocol`. A dunder
  owner with no related test, in a workspace whose tests import its class,
  its module, or anything from a package above it, reads `static_unknown`
  with the `dynamic_dispatch` limit instead of `no_static_path`: the adapter
  cannot bind a unittest mixin's `self.Cache`, a test-local subclass, or a
  public API that builds a private subclass (a descriptor's `__get__` behind
  a decorator) to the owner class. A nested class (`Outer.Inner`) is reached
  through its outermost class, `Outer.Inner(...)` after importing `Outer`;
- a changed or new default on a parameter line inside a multi-line `def`
  header is read like a one-line header change: each name on the line must
  be a declared parameter of the owner with a default, and when every strong
  related call binds that parameter the default is never reached and the
  line is not credited `exposed`. A keyword argument never binds a
  positional-only parameter. Methods, constructors included, fail open:
  subclasses and `cls(...)` factories construct through receivers the
  adapter does not see;
- module-level owner: a local bound by an import of, or from, the owner
  module.

A module-level `NAME = <literal>` edit (#9423) relates as `module_value_call`,
an oracle-eligible relation, when a test's straight-line `assert` provably
holds under one of the two literals and fails under the other. A test that
expects the new value is the usual one in a pull request (#23499; for strings
#12950). A test file the diff edits was written for the new value: it counts
only when the new value passes, and only with one `==` or `is`, or the truth of
a call that returns a `bool`. The module
binds `NAME` once (no `global`, walrus, attribute write, star import or dynamic
namespace writer), the edit is the file's only changed line, no test file
writes the attribute, and the test keeps its imported names. Reader functions
must retain their binding too: same-module walrus/attribute replacements and
workspace foreign writes withhold the reader's credit. Attribute targets come
from the parsed statement tree, including parenthesized, unpacked, annotated,
loop/context and spaced targets; comparison reads and annotations without values
are not writes. An unparseable foreign source retains word-based write uncertainty;
references to its module name, malformed test/initializer/conftest files, hidden
loader spellings or package export uncertainty withhold credit globally. An
unreferenced malformed production module alone does not erase exact credit.
The workspace word index is bounded; overflow withholds credit. This is a bounded
source read, not a complete import or reflective-execution graph. The assertion
reads `NAME` itself or calls a module function with literal arguments whose
body is one `return` expression over its parameters, literals and `NAME`; a
name, call, operator or value kind outside that bounded evaluator decides
nothing and the edit keeps the `missing_import_graph` abstention. A module
reader may use an f-string whose literal segments and interpolated
expressions all evaluate to strings under the same bounded evaluator (#12950).
Interpolation has no conversion (`!s`, `!r`, `!a`) or format specification,
including an empty specification, and the resulting UTF-8 string is at most
65,536 bytes on each evaluated side. Non-string values and custom formatting
remain unresolved. F-string text that merely spells the constant name is not
a read. All existing binding, import, writer and activation guards remain
required.

A string-to-string module constant edit additionally requires a positive,
per-changed-file module-import identity fact from the workspace producer. The
fact defaults to false; an import spelling alone cannot establish it. It
requires a complete source view, intact regular package paths, and no competing
source module, source package, compiled shadow, unchecked bytecode or unresolved
configured import root. The canonical root `pyproject.toml` setting
`pythonpath = ["src"]` is admitted only when the physical, scanned `src` layout
and every accepted owner-module spelling satisfy that custody proof. The
existing global import uncertainty flags remain unchanged. This requirement
precedes every string-value route, including direct and forwarded old-value
pins and the older `flips` fallback. Opaque foreign reflection, import hooks,
non-byte-exact bindings and dunder writes also withhold string evidence; a
positive physical import fact does not override those binding facts.
A competing `tests/fx/core.py` or
`tests/fx/core/__init__.py` returning the asserted value cannot lend reach,
discrimination or repair guidance to an edit of `src/fx/core.py`. Without the
positive fact, the string edit retains unknown reach and no repair card, even
if an exact current pin was added to the test.
String reader spellings are restricted to the checked owner-module paths and
their aliases or module receivers. A package re-export or sibling forwarder
has an additional import identity that the changed file's fact does not prove,
so those string routes remain unresolved. In particular, a shadow of
`wrapper` cannot borrow `fx.core` custody through `from wrapper import greet`
or `import wrapper; wrapper.greet(...)`.

For an admitted string-to-string module constant edit, a direct call to such a reader
compared with an independent string literal can establish either truth
direction: an exact equality pin of `greet('bob') == 'hello, bob'` distinguishes
`GREETING = 'hello'` from `GREETING = 'hi'`, and the current pin
`greet('bob') == 'hi, bob'` distinguishes the same edit. Both returned values
must resolve to strings within the 65,536-byte bound; the comparison must have
one operator and two operands, with the call on either side of `==` or on the
right side of `in`/`not in`. A membership assertion that changes truth is a
strong discriminator while retaining its `relational_check` oracle kind.
Outer boolean expressions, conditional wrappers, comparison chains and an
unevaluated call spelling supply no new string-reader credit. The original
source assertion and every preceding assertion are read in full: a normalized
strong `and` conjunct cannot erase a false prefix or invent an executed call.
Every preceding assertion must resolve true on both sides. Only a fully
evaluated exact current pin, false before and true after, may be in a test
edited by the same diff; edited weak assertions, edited membership discriminators and edited
old-side pins stay ineligible. Lambda, dataclass and non-string direct-read
and forwarder paths retain their existing old-true/new-false convention.
An admitted direct string-constant read also retains that direction; the
reverse distinction is specific to the bounded direct reader comparison.

An unchanged test with exactly one direct string membership assertion may
instead establish weak observation: the call resolves through the same
binding, import, writer and activation guards, the assertion evaluates true on
both sides, and the returned strings differ. For example, `assert 'bob' in greet('bob')`
accepts both `'hello, bob'` and `'hi, bob'`. Its separate
`module_value_reader_call` relation establishes reach, a reader `return_value`
flow sink and weak observation/discrimination; it is never a strong
`module_value_call` credit. The finding is `weakly_exposed` and names the
selected call with an exact current-value discriminator, such as
`greet('bob') == "hi, bob"`. The suggested Python string literal preserves
control-character escapes. The selected test, node id, source line when names
collide and verify command stay attached to that same reader witness.
The existing canonical module-constant gap identity is retained when the pin
is added; return-value repair guidance follows the supplied sink without
changing that identity. The existing Python gap-bound repair start is
available only when the resulting record passes the shared agent-packet
validator; missing verification data still refuses the route. Adding the
current exact assertion, including after the original membership assertion
in an edited test, exposes that same gap and removes its repair card. Both
weak observations and fully evaluated string pins retain the concrete reader
return sink with propagation `yes`; strengthening the oracle does not erase
that established return path. Generic scalar and other module-value credits
do not gain this string-reader propagation witness.
The real producer regression uses the canonical `src/fx/core.py` layout and
its configured import root. Adding a competing test-root module or package
withdraws both the weak route and exact-pin credit; removing only that shadow
restores the existing validator-complete route.

Both-false assertions, equal reader returns, discarded or unresolved calls,
and guarded or rebound consumers supply no actionable weak witness. A
recognized string replacement in this sole-line path with no bounded
discriminating or weak reader evidence stays `static_unknown` with
`missing_import_graph` and unknown reach; it does not claim that there is no
consumer path and offers no repair card.

A body-only edit of
a top-level `NAME = lambda a, b: <body>` binding (#9619) credits the same way:
the parameters are unchanged positional ones without defaults, `*args` or
keywords, `NAME` is bound once in the old and new module, no file writes or
patches it, and the bound expression over the parameters and literals is inside
the same evaluator; a test that calls `NAME` with literal arguments in a
straight-line `assert` that holds with the old body and fails with the new one
is the oracle, and only then is the lambda-syntax limit lifted. A changed
parameter list, a default, a body outside the evaluator, a second binding or a
test that shadows, patches or may skip the call keeps `unsupported_syntax`.
Without the bounded weak string-reader observation above, a value no assertion
distinguishes is not graded as a gap. A default edit of a field in
a plain `@dataclass` class (#9619) relates the same way: the class is a
top-level `@dataclass` or `@dataclasses.dataclass` with no arguments, bases or
keywords, imported from `dataclasses` and bound once; its body holds only
annotated fields, a docstring, `pass` and methods, with no `__init__`,
`__post_init__`, `__new__` or attribute hook and no `ClassVar`, `InitVar`,
keyword-only or `init=False` field; and the edited line swaps one literal
default under an unchanged name and annotation. A straight-line `assert` that
builds the class from literals, leaves the field unset and reads it through an
undecorated one-`return` method or an attribute is the oracle when it holds with
the old default and fails with the new one. For this read the evaluator adds floats
(`+`, `-`, `*`, `/`, comparisons and unary signs, declining integers beyond 2^53)
and the unshadowed builtin `round` in its one-argument form or with a
non-negative integer digit count of at most 20.
An explicit value for the field, a field default that is `field(...)` or
computed, a method outside the evaluator, a rebound class or field, or a test
that shadows, writes or may skip the construction keeps `decorator_indirection`.
The class body must also run nothing the model does not evaluate: a field call
other than `field(default=<literal>)` or `field(default_factory=list|dict|set)`
with the builtin unbound, an annotation other than an unbound builtin name, a
non-literal parameter default or non-builtin annotation on any method (async
included), or a decorator other than an unbound `property`, `classmethod` or
`staticmethod` keeps the abstention, and a test that requests a fixture is not a
reader (directly parametrized arguments are not fixture requests).
An operator swap among `+`, `-` and `*` in the single `return` of an
undecorated module function that calls an imported workspace function (#9619)
is read without following the import: the line moves only the operator, so
the call returns the same whole number `X` before and after. The call is a bare
name that resolves to exactly one undecorated module-level function, bound once
and rewritten nowhere, over parameters and literals, and the other operand is
an expression over parameters and integer literals. A straight-line
`assert owner(<literals>) == <integer>` of a test that names the owner through
an import it does not rebind fixes `X` through the old operator (taking the
assertion to hold before the diff, as for any passing test), and is the oracle
when the new operator over that `X` gives another value; only then is the
`missing_import_graph` limit lifted. An assertion both operators satisfy, a
non-literal, keyword or short call, a second call, a division, a changed
operand, side or argument, a decorated, unresolved, ambiguous or rebound
callee or owner, a patched owner, any workspace file reachable from the owner's
or the callee's module through imports that defines `__add__`, `__sub__`,
`__mul__` or a reflected form (its result need not be the pinned number), or a
test that rebinds, writes or may skip keeps `missing_import_graph`. The
guarantee is bounded: the pass does not prove the call returns an ordinary
integer. An exact integer assertion is taken to describe the returned value,
and the abstention covers only arithmetic defined in reachable workspace
files. A third-party or dynamically built type with its own `+`, `-` or `*` is
not visible to this scan, and a pinned number it produced may not behave as the
algebra assumes. An edit that changes only the value of integer literals on a line that calls an
imported symbol (`islice(seq, 0, None, n)` to `islice(seq, 1, None, n)`,
`chunks[-1]` to `chunks[-2]`) lifts `missing_import_graph` on token equality
alone: the old and new lines must lex to the same tokens except integer
values, so no callee, keyword, operator, operand, string or float moved (#9226).
The abstention is lifted only when a strong exact oracle observes the owner;
no test, a smoke assertion or an assertion on another value keeps it. The callee
is not evaluated, so a strong exact oracle that reaches the owner is
not credited as `exposed`: the finding is `weakly_exposed` with no nameable
discriminator, no canonical gap or flow sink, no `suggested_*` repair card and no
next step. Any other limit that applies (rebind, dunder dispatch,
heuristic-only relation, `caplog` evidence) still wins. Without the old
line the limit stays.
A function defined under a
decided module-level `if sys.version_info >= (3, 0):` condition (the only
decided shapes are Python 2/3 version tuples, with `sys` the single plain
import) is an ordinary function owner when its name has no other live
binding (including walrus replacements), and no module-source write or
uncertainty may replace `sys.version_info`, including an annotated attribute
target. A definition in the dead arm stays with the `<module>` abstention.
The workspace pass also withholds conditional-derived owners when another file
may replace the callable or `sys.version_info`. Definitions
under other module-level conditions follow the Conditional Definition
Amendment (#20409). Physical continuation indentation
never makes a trailing `return` safe before the asserted value read; ordinary
multiline setup remains eligible. A generator test lends no executed-body credit.
Formatted strings remain uncertain in this bounded admission because their
expressions can carry generator syntax. Statement identity uses the reported
source assertion, independently of the boolean oracle's normalized gate text.
A workspace assignment to a function's `__code__`, `__defaults__`, `__kwdefaults__` or
`__closure__` can replace a reader without rebinding its name, so it withholds the module
constant's credit for scalar and table constants alike (#10626).

A method written under an `if` or `try` in a class body is its own owner, named
like any other method of the class (#21803). A test of another method does not
credit it. When another branch, or the class body itself, also defines the name,
a test that calls it may run the other version. A related test then leaves the
finding `static_unknown` with a limit that names the method. One case stays
decided: when every other version only raises, the working version keeps the
credit a test of its result earns. `x = None`, an `@x.setter` pair and an
`if TYPE_CHECKING:` block are not second versions.

A `def` inside a `with`, `match`, `for` or `while` of the class body is its own
method too, except in a loop that also reads the function by name. These
bindings count as another version: a `def`, a plain, annotated or tuple
assignment, an import, a loop or `with` target and a nested class. One that
always runs later in the class body (`dump = alt`, a second `def dump`, `del
dump`) replaces the method: a finding an assertion would credit reads
`static_unknown` instead. One that a later `def` always overwrites does not
count, nor does a wrapper that receives the method (`dump = decorator(dump)`).
A stand-in may assign its message before it raises. The `else` of `if not
TYPE_CHECKING:` never runs. When the class body or a line of the file gives
`TYPE_CHECKING` a value other than `False`, it is an ordinary condition. When a
branch may leave the method out, an assertion credits it only if a failed call
would fail the test: not after a `try`, `suppress(...)` or `hasattr(...)`, nor
inside a `raises(...)` block. The same limit applies when something else may
supply the name: a base class, `__getattr__`, a class decorator, a metaclass,
`Box.dump = ...` or `setattr(Box, ...)`. A base in the same file with no bases
of its own is ruled out when the file defines the method only once; so are
`object`, `ABC`, and `dict` or `list` for a name they lack. A base class and
`__getattr__` do not count when the other arm of the same `if` defines the
method too. For a method the class body always defines, a walrus target, a
write through `vars()` and a write from outside the class body are not read
here.

A method owner's boundary input comes only from a call that runs the owner
(#11044). A `.method(...)` call whose receiver is bound to another class
supplies none: an inline construction `Other(...).method(...)`, a test-body
local bound once by plain assignment to such a construction, or the imported
class itself (`Other.method(...)`). Inside parentheses the construction
must be the whole expression: a grouped conditional or boolean receiver
(`(Eligible() if c else Other())`) may evaluate to the owner and is not
judged. Another class is a CamelCase callee (an uppercase first letter and
at least one lowercase letter, so an UPPER_CASE constant or module-level
instance such as `DEFAULT_ELIGIBLE` is not a class) whose first segment the
test imports and does not rebind, whose last segment is not the owner
class's name, and that is not one of the owner class's local names nor
reaches through one. A name bound any other way (`E = Eligible` in
the test module or body, a loop target, a class of the test file) is not
judged, so an alias of the owner class keeps its credit. A subclass of the
owner counts as another class, as it does for the relation layer; that is
missed credit, never added credit. Other receivers (`self.x`, a fixture, a
factory call, a rebound local, an annotated or `with ... as` binding) are not
judged by this rule. When the remaining owner calls
place no input at the changed boundary, the finding is `weakly_exposed`.

A method owner's comparison that reads a field through `self`
(`self.balance >= amount`) takes the field's value from the test's build of
the receiver when the constructor decides it (#21435). The owner is a plain
method of a top-level class whose `__init__` stores the parameter unchanged,
as the constructor rows (#17850) read it; no other method stores the field or
lets `self` escape, no function or class nested in a method or in `__init__`
stores it, the class scope does not bind the name, no statement of
the module assigns, augments or deletes an attribute reached through the
class name (`Account.__init__ = _init`, `Account.balance = property(..)`),
hands the class on as a value (`A = Account`, `patch(Account)`) or binds its
name again (`Account = Low`), and the module names no `setattr`, `__dict__` or
`vars(`. The test runs under
no fixture, hook, conftest or module code that substitutes an imported name
(`fixture_substitution`), and its file writes no dunder or same-named
attribute. A conftest that changes the class under another name
(`c = p.Account`, then `c.__init__ = _init`) is not seen. The test imports the class from
the owner's module, builds it exactly once with arguments the constructor
rows read whole, and calls the method only on that object: inline
(`Account(100).can_withdraw(100)`), through one local bound once to the
build and used for nothing else, or through one fixture parameter used for
nothing else whose fixture is a plain function-scoped one whose whole body is
`return Account(<literals>)` with the class imported from the owner's module.
A test with a nested function, lambda or
class, a receiver from any other fixture or a setup hook, a second build, or a test
that writes the field or hands the object on lends no field value, and the
call keeps the earlier reading. So does a comparison the call may not reach:
one in an `and`/`or` chain, a comprehension or a lambda, or on one line of a
longer statement, one inside a loop, `try` or `with`, one the method holds twice, and one under or after an
`if` that the call's own arguments do not decide the needed way. When the edit
does more than move the boundary of one comparison (`self.balance == amount`
to `self.limit == amount`, `>` to `<`, another operand), equal operands can
give both versions the same result. The call then gets the field values only
when they read the old and the new comparison and give two different results.

A boundary input that a test passes as a plain name resolves like a literal
when the name is bound once in the test body, by a top-level single-target
assignment of a literal before the call (#10707). The test is parsed; the name
is refused if it is a parameter, is stored, deleted, imported, declared
`global`/`nonlocal`, bound by a `for`, `with`, `except`, walrus, comprehension,
nested `def`/`class`/`lambda`, tuple unpack or augmented assignment, or if the
body contains a `match`. A refused name stays unresolved, so the verdict is
the weak one.

A predicate that compares a local resolves through the local when the owner
binds it exactly once, as a statement of the owner body above the predicate,
to one parameter or to that parameter under `abs`, `float` and `int` in any
nesting (`n = abs(float(value))`, #17746). The local must not share a
parameter's name, the parameter must not be rebound, and the module must not
bind a name the chain calls. The value is computed only where the literal's
text makes it certain: a plain decimal integer for `int`, a plain decimal
integer or `d.d` float for `float` and `abs`. Any other derivation or literal
leaves the operand unresolved for every call, so the verdict is the weak one.

The same input also resolves when the name is a scalar-literal constant of the
test's own module (`THRESHOLD = 50` above the tests, #10707). The module must
bind it exactly once at top level, with no `global` rebind, no attribute
assignment of it, no dynamic namespace write and no opaque construct; the
test must not bind the name in any scope (parameter, store, loop or
comprehension target, lambda or nested parameter, import, `match`); the body
must not mention `monkeypatch`, `patch`, `setattr`, `globals`, `vars`, `exec`
or `eval`; the module must hold no code that runs outside the tests (autouse
fixture, `pytestmark`, setup or teardown hook, module-level call, or a
`conftest.py` on the directory chain that declares a fixture or hook); and a
test file that the diff also changes gets no credit. Anything else keeps the
input unresolved. A plain write to the constant from another file that runs
before the test (a sibling test module assigning `module.THRESHOLD` at
import) is not seen; no extra fact is read for it.

An argument the test computes from its own integer locals resolves to its
value (#17881): `x = 3` then `clamp(x + 2)` is read as `clamp(5)`. Every name
must be one the rule above binds to an integer literal; with the names
respelled as their values, the argument is read as the closed integer
expression RIPR-SPEC-0260 describes (`+`, `-`, `*`, `**`, a sign and
parentheses). A float, a division, a bitwise operator, a bool, a call such as
`abs(x)` and a name that rule refuses stay unread, so such a call binds no
input, as before.

A changed line whose old and new text differ only in a trailing `#` comment or
in whitespace between tokens emits no probe (#10706). Both lines are lexed and
compared by the source spelling of each token, so the statement is the same
code; a `#` inside a string, a respelling (`0x1` to `1`, a requoted string), a
changed token or a changed indentation is still an edit, and a line that does
not lex alone (part of a multi-line construct) stays analyzed. A line inside a
string literal that crosses a line break is string content, so the guard does
not apply there, on either the new line or its paired old line (read from the
reconstructed old source); a file that cannot be lexed to rule that out gets no
guard. No gap id or
discriminator can then embed comment text.

A one-line module-level dict literal of unique `str` or `int` keys and scalar
values (#9619) is a constant of the same kind, read only by a module function
through `NAME.get(key[, default])` or `NAME[key]`; a test reading the table
itself, a `bool` lookup key, a missing key without a default, a computed or
spread entry and a multi-line literal decide nothing. The table is mutable in
place, so credit also requires that no source mention `NAME` other than as an
import or export, a `.get` read or a subscript read on a line that binds
nothing (the owning module's defining statement aside): a store through a
subscript, `update`/`setdefault`/`pop`, an alias, a renamed import, an
f-string mention (multi-line included), a statement sharing a `;` line with an import, a lexing error, or a file using a reflective spelling (`getattr`, `dir`,
`getmembers`, `locals`, `__globals__`, `attrgetter`, `eval`, `compile`, `inspect`, `gc`,
`__code__`, `__defaults__`, `__kwdefaults__`, `__closure__`) that mentions the table or its
module withholds credit. A reflective file withholds credit for the tables of every module in its import
component (files linked by an import word naming another file's stem or package `__init__.py`, in either
direction, plus every `conftest.py` component; import statements are read across parenthesized and backslash continuations by the lexer, so a bracket in a comment or string does not end one), because the module it reflects over may be another
file's re-export, or be handed to it as an argument, with no word of the file naming it. A reflective
file that also loads modules by a runtime name (`importlib`, `__import__`, `sys.modules`, `eval`, `exec`, `compile`, ...) withholds
credit for every table. Reflection over modules outside that component keeps the credit. A definition after a `;` is discovered like one at the start of a line, so an explicit
line continuation cannot hide a table from the foreign-store scan.
Preceding assertions must evaluate true under the same bounded old/new scope
before a later assertion can supply the value-flip credit.

A scalar or table constant's reader may also be reached through one forwarding
hop in a sibling module (#9619). A test that imports `quote` with `from
pkg.quote import quote [as name]`, where `quote`'s body is one `return` calling
`lookup` bound by `from .table import lookup [as local]`, relates as
`module_value_call` when the assertion holds through the old reader and fails
through the new one. The conditions are:

- the owner module is not `__init__.py` and sits in a regular package (its
  `__init__.py` is a workspace source), does not mention the forwarder
  module's name, and loads inertly: its top level holds only a docstring,
  `pass`, `from __future__` imports, assignments of literals (dict, list and
  tuple displays of constants included) to plain non-dunder names or
  `__all__`, with an optional annotation that is a string or, under
  `from __future__ import annotations`, a bare name, and undecorated `def`s
  with literal defaults and annotations of the same kinds.
  It imports nothing else, not even a standard-library module, because a
  test-root module can take a standard-library name and calls such as
  `pickle.loads` or `pydoc.locate` import by a string. Loading it therefore
  never imports the forwarder module;
- the forwarder module is a non-test sibling in the same directory (not
  `__init__.py` or `conftest.py`) whose source spells `from .<stem> import`; at
  most 16 such siblings are read per changed file, and more reads none;
- loading the forwarder module runs nothing else: its top level holds only a
  docstring, `pass`, `from __future__` and level-1 `from .<stem>` imports,
  assignments of literals to plain names other than dunders (`__all__`
  aside, so `__package__` cannot redirect the relative import), and
  undecorated `def`s whose defaults are literals; an annotation is absent or
  a string, or a bare name under `from __future__ import annotations`, so
  loading never evaluates one;
- the local name and the forwarder are each bound once in that module; the
  forwarder is a top-level `def` with positional parameters and no defaults,
  and it calls the local name with positional arguments only;
- the test reaches the forwarder only through a `from` import of the
  forwarder's own name whose module path ends with the forwarder's package
  directory and module (`rates.quote`), never through a module receiver,
  which a package `__init__` may rebind, or a path that drops the package,
  which breaks the relative import; its module path does not start with a
  standard-library name;
- the forwarder module gets its own write view of every other workspace file:
  a write of the forwarder or the local name, a code-slot or dunder write,
  reflection or a non-byte-exact name anywhere, or another file, extension
  module or compiled package sharing the forwarder module's name withholds
  credit, as do reflection, a dynamic writer or a dunder assignment in the
  forwarder module's own source, and a shared name of the owner module;
- inside the forwarder only its parameters are bound (the owner's constant is
  not), and the reader it calls is evaluated with no forwarder of its own, so
  a second hop decides nothing.

Along a module's dotted path from any import root, read from its whole path
and from the path below a `src` layout root (any depth) or a top-level `lib`
root, a package with an initializer of any kind or a source module named for
a leading component that is not the module's own ancestor
(`tests/shapes/__init__.py` or `tests/shapes.py` for `shapes.rates.quote`)
shadows the module's package under pytest's prepend mode. An import root
that is itself a package below the workspace root (it holds `__init__.py`,
as `tests/` does when `tests/__init__.py` exists) is skipped by this rule:
pytest inserts the first directory above a test that has no `__init__.py`,
so it never puts a package directory on `sys.path`. It withholds the
credit of every pass that refuses a shared module name. A shadow reached only
through another suffix of the path is not checked.

A change to the single `return` of an undecorated module function or method
that no test calls directly (#9226) relates as `module_value_call` to a test
whose straight-line `assert <entry> == <literal>` holds with the old body and
fails with the new one, evaluated through a chain of model callables. The
changed line is the file's only changed line. A model callable is a top-level
undecorated synchronous `def` with plain positional parameters (no defaults,
`*args`, keywords, or annotations other than a bare name) whose body is one
`return` after an optional docstring, bound once in the module, with no
`yield`, `await` or `:=`. It may also be such a method of a model class: a
top-level class with no bases, keywords or decorators, bound once, whose body
holds only a docstring, `pass` and `def`s, with no method whose name starts
with `__` (dunder or name-mangled), no method defined twice or bound by a
walrus or `global`, and no `def` carrying a decorator, a default, or an
annotation other than a bare name or string (each runs while the class body
does), built as `Class()` with no arguments. Inside a callable a name is a parameter, and a call is a bare call
of a model function or class of the module, or a method call on an instance
of a model class (the method's receiver, a parameter holding one, or
`Class()`), all with positional arguments. Values
and operators are the module-value evaluator's integers, booleans and strings,
plus `str * int` repetition (at most 4096 characters) and `.upper()`/`.lower()`
of an ASCII string. The test reaches the entry through a function or class it
imports with `from M import name` from the owner's module and does not rebind
(`import pkg.mod as alias` and `from pkg import mod` read `mod` as a package
attribute, which `pkg/__init__.py` may rebind, so they do not count), or through a local it binds once to `Class()`
of a model class before the assertion and uses only as a method receiver (a
local bound to a model function's result runs that function, so it is not one). The test is
undecorated, defined once in its file, requests no fixture, has no autouse
conftest fixture that may skip it, and runs nothing before the assertion but
other assertions, `pass`, a docstring and its local bindings. A workspace file
that writes or patches any name the chain runs, a code slot, or any dunder
attribute (`__new__`, `__getattribute__`, ...; in the owner module too)
decides nothing, and the finding keeps its verdict. So do `__class__`,
`__bases__` or `eval` in the owner module, a call nesting deeper than 16, more
than 4096 calls, and any name, call, operator or value outside that model.

For a changed module function, the same evaluator also reads a scalar from
`return [f("value") for f in (str,)][0]` (#19111). The iterable is a
one-element tuple or list containing the unshadowed builtin `str`, `int` or
`bool`. The target calls that constructor on one literal of the same type.
There is one generator, no filter and the index is the integer zero. Both
sides must qualify. The owning module has an unambiguous import path and
contains only strings and plain function definitions. The function may
define plain nested functions before its return. It accepts positional
arguments with optional literal defaults, and the call supplies only
literals within its declared arity. A possible competing binding or
workspace write to the constructor withholds this reading. Access to the
implicit `__builtins__` mapping in another file also withholds it because
that file can replace a constructor through the mapping. The assertion
must still pass on the old result and fail on the new result.

Reflection refuses the credit wherever it appears, in the owner module or in
any other workspace file: a reflective spelling (`getattr`, `dir`,
`getmembers`, `locals`, `inspect`, `gc`, `exec`, `compile`, `attrgetter`,
...), a frame or a function's globals (`__globals__`, `f_globals`,
`f_locals`, `_getframe`, `currentframe`, `f_back`, `tb_frame`,
`get_referrers`, `get_referents`), `gc.get_objects`, `setattr`,
`__setattr__`, `delattr`, `__dict__` and `vars`, or the import system
(`sys` with `modules` or `path`, however imported, `addsitedir`,
`meta_path`, `path_hooks`,
`path_importer_cache`, `__path__`, `pkgutil`, `extend_path`, `importlib`, `__import__`,
`import_module`, `exec_module`, `reload`). Such code can write a module
namespace under a name built at runtime, or hand an importer a different
module, so no name it mentions bounds what it changes. Another workspace file
with the owner's module name (its file stem, or its package directory for
`__init__.py`) refuses it too: under pytest's default `prepend` import mode,
an extra import root, or a package `name/__init__.py` beside `name.py`, the
test's import of the owner's dotted path may load that file instead. So does
a compiled extension module of the owner's name beside it (`ledger.*.so`,
`ledger.so`, `ledger.pyd`, or `__init__.*.so` for a package's `__init__.py`),
which the import system loads before the source.
A non-ASCII character in a name or an f-string, in the owner module or any
other workspace file, refuses the credit: Python NFKC-normalises identifiers,
so a fullwidth `_ｐad` rebinds `_pad`, while the credit's name matches are
byte-exact. So does a PEP 263 encoding declaration other than UTF-8 in any of
those files: in UTF-7 an all-ASCII comment can decode to a second line of
code. A NUL byte or a carriage return not followed by a newline refuses it
too: CPython breaks lines on a lone `\r`, so it and the scan disagree on
which line holds a declaration. An unchecked-hash pyc (PEP 552) of any
workspace source refuses it as well, since CPython loads it without comparing
it with the source. Timestamp and checked-hash pycs are trusted the way
CPython trusts them; the residual risk is a stale timestamp pyc after a
same-size edit whose mtime lands in the compile second or is restored
(`rsync -t`, `tar`, CI caches), which CPython itself would load. A pytest or
tox configuration (including `pytest.toml` and `.pytest.toml`) beside any
workspace source, or above one, whose
`pythonpath`, `python_paths` or `PYTHONPATH` setting names anything but its
own directory refuses the credit: any other entry (an archive, a directory
the workspace walk excludes, a root holding only compiled extensions, a path
outside the workspace, an expansion such as `{toxinidir}`, or entries that
cannot be read off its lines) can hold code the scan does not read.
`pythonpath = ["."]` keeps it. Any `addopts` refuses too, since its shell
split `-o pythonpath=...` can be quoted past any word match. TOML
configurations are always parsed, so an escaped key counts, every
`pythonpath` key at any depth counts and a mention outside such a key
refuses; an INI value runs on across blank and comment lines, as iniconfig
reads it. A compiled extension or sourceless `.pyc` in any directory that
holds a source or lies above one (pytest's prepend mode can put any of them
on `sys.path`) named like the owner or one of its packages (a
compiled `__init__` counts as its package) refuses it, and so does one in a
package directory below such a root along a dotted path the owner can be
imported by (`tests/reach/ledger.pyc`, which pytest's prepend mode puts
ahead of `reach/ledger.py`), as does a package directory named for the
whole path with an initializer of any kind (`tests/reach/ledger/
__init__.pyc`) other than the owner's own package. A test import whose
top-level module is a standard-library name (`from math import floor`)
never credits a workspace `math.py`: the built-in and frozen importers run
before any path entry, and pytest has already imported many pure-Python
stdlib modules.
What the environment supplies is outside the static claim and stays a
residual risk: a `PYTHONPATH` or `PYTEST_ADDOPTS` set by the caller (a
Makefile, a noxfile, CI configuration, `.envrc`), a `.pth` file in site packages, or an installed
non-editable copy that wins over the checkout (#10969). A test whose module has header effects is
refused like one under a conftest with effects. Because these are
whole-word matches over every workspace file, the credit rarely applies in
repositories that use reflection anywhere; that is missed credit, not a
wrong verdict.
`__setattr__`, `delattr` and the frame words, like `setattr`, also mark a file
as a dynamic writer for every module-value pass.

A `def name(`, `async def name(`, or `class name(` header in a test defines a
local; it is not a call of `name`.

A title, a fixture name, a file stem, or an object-member use such as
`order.loyalty_price` on a receiver that is not the owner module is not a
reference to a free-function owner.

## Probe Facts

Probes the adapter must generate (syntax-first):

- predicate probes for changed `if`/`elif`/conditional-expression
  boundary conditions
- return-value probes for changed `return` and final-expression shapes
- error-path probes for changed `raise` statements and `try`/`except`
  shapes
- field probes for changed attribute assignments
- call probes for changed function and method calls including argument
  changes
- mock-interaction probes for call surfaces resolved through a syntactic
  `mock.Mock()` / `MagicMock()` initializer

The adapter must not emit a probe for a change that both source versions parse
as an edit inside a real module, class, function, or async-function docstring.
It must derive this from AST string-expression spans in both source versions,
not from triple-quote text alone. Assigned strings, f-strings, and a behavioral
line replaced by a newly introduced docstring remain analyzable.

A line of a module's `__all__` is read the same way when the edit only lists
more names (#20256). On both sides every `__all__` binding must be a top-level
literal list or tuple of strings, or a `+=` of one, on lines of its own, and a
list may not be added to a tuple, which raises. Every old name must still be
listed after the last of them, and an annotation must stay as it was. The file
may not name `__all__` anywhere else, comments and strings included, because
code that reads the list can act on a new entry; a module-level, undecorated
`def __dir__(): return __all__` is the one reader allowed, since it only lists
the names again (#21212). A removed or renamed entry, a
computed list, and the first `__all__` of a file that already had code keep
their findings, since each can change what `from module import *` binds. Other
code removed where a quiet line now stands keeps its own finding. The reading
does not check that a newly listed name exists in the module.

A line of `__lazy_modules__`, the list PEP 810 reads to load the named modules
lazily, is read like an import line on each side of the edit (#21499), added or
removed. It must be the file's only mention of that name: one top-level literal
list, tuple or set of strings on lines of its own. A computed list, a list
with a second name (`__lazy_modules__ = LIMIT = [..]`) and a file that reads the
list keep their findings.

The adapter must not emit a probe for the one-line `def` header of a new
function (no removed counterpart) whose body holds another added behavior
line: the body lines carry its behavior. A header with a default value, a
changed header, a one-line `def f(x): return x`, and a multi-line header keep
their probe.

A changed default value on a one-line method header (`def dump(self, n=1):`
to `n=2`) reads no `exposed` when every strong related test calls the method
through a receiver (`Box().dump(7)`, `b.dump(n=7)`, `Box.dump(7)` on a
`@staticmethod` or `@classmethod`) and binds the parameter in each call,
counting `self` or `cls` as filled by the receiver (#21821). The rule that a
free function already follows then applies. A constructor or other dunder, a
decorator other than those two, a multi-line header, an instance method called
through its class or a class receiver (`Box.dump(b, 7)`, `Sub.dump(b)`,
`type(b).dump(b)`), a bare call of the name, and an unpacked argument keep the
earlier reading. So does a default the tests can reach another way: the name
in a test body other than as a read call (`g = b.dump`, `getattr(b, "dump")`,
`Box.dump.__defaults__`), the name in a related test file outside its test
functions (a fixture, `setUp`, a helper, a subclass), and a use of the name in
the owner's own file at module scope, inside the method, or inside a function
whose name a test spells (`def save(self): return self.dump()` with
`b.save()` in a test), or inside a dunder Python runs without its name
(`__str__`, `__eq__`). Any other workspace file that spells the name, except
as a method call (`.dump(`) in a test file, keeps the earlier reading too
(`def main(): return Box().dump()` in another module, `f = b.dump` in another
test file).

In a diff, a fully added wrapped statement or compound header can produce
one finding (#21522). Its lexical boundary includes nested brackets and
explicit joins and stops before the suite. All physical lines must be new.
A partial edit, a line shared by statements, or disagreement between any
fragment and the whole statement on owner, verdict, RIPR stage states,
related tests, limits, oracle evidence or repair target keeps the individual
findings. A shape
inferred only from an unlinked fragment (such as a call inside a condition)
can take the full statement's shape. A change to the evidence cannot.

The grouped probe starts on the opening line. Its expression preserves the
exact multi-line source for identity and navigation. The digest shows the
joined code and names the full line range, including when hidden. Changed
and candidate line counts keep their physical meaning. Probe and finding
counts count the statement once. Deleted lines keep the base-side rules.

In diff mode the adapter must not emit a probe for a line of a multi-line
`def` header that only names parameters or opens or closes the header
(`self,`, `key: int,`, `*args,`, `*,`, `def name(`, `):`, `) -> bool:`),
when the paired old line, if any, has the same shape. A parameter default, an
annotation with a call, a trailing comment, and a `)` that closes a call in a
body keep their probe.

A `def` header whose edit changes only annotations, layout or comments normally
gets no probe on either side, however its lines pair in the diff (#21212). The whole
header of the same function is compared: its qualified name must be defined
once in each version of the file, and async-ness, parameter names and order,
default sources and the `/` and `*` markers must be equal. A decorator other
than `abstractmethod`, `classmethod`, `final`, `override`, `property` or
`staticmethod` keeps the probe, because it may read the annotations at run time
(`@app.get`, `@validate_call`). A body statement on the header's last line
keeps that line analyzable.

One exception applies to both header rules (#21928). A collected top-level
test can compare `typing.get_type_hints(f)["x"]` or `f.__annotations__["x"]`
with `is` or `==` in its first statement. The reader follows an absolute import
of the function or a directly named module (`import fx.core as m`, then
`m.f`) to a unique, undecorated module function. A replacement binding or
possible workspace write to the function or its annotations prevents the
link, even if the write is to a same-named attribute elsewhere. A possible
replacement of `get_type_hints` rules out only the helper read. When the same
parameter or `return` key has different simple type names on the two sides,
the new annotation line keeps a finding even across a rewrap. Only tests
reading a changed key on that line get the `annotation_read` relation.
The finding is `static_unknown` because two names can resolve to the same
type. A call alone gives no evidence about the annotation. The reader does
not follow a local holding the mapping, a class decorator or a registration.

A changed file under the `benchmark_dir` of an `asv.conf.json` (or `.jsonc`) in
one of its parent directories is benchmark code (#21212): it gets no probe and
is counted and named with changed test files. `benchmark_dir` defaults to
`benchmarks`. A `benchmarks` directory with no such configuration, a
configuration that does not parse, and a directory that is the configuration's
own or leaves it stay production code.

A changed file under an `examples` folder is example code (#21428), with no
probe and counted and named the same way, when all of these hold:

- the folder sits beside a `pyproject.toml`, `setup.py` or `setup.cfg` and has
  no `__init__.py`;
- no test file, `conftest.py` or `def test` lies in it, and no link from
  outside leads into it;
- no Python file outside the folder, and no doctest in it, imports the changed
  module, itself or through another example. An import counts at any place in a
  line, under the folder's name or under any tail of the module's path below
  the folder (`app`, `shop.app`, or the package `shop`, for
  `examples/x/src/shop/app.py`). A relative import that finds its module
  outside the folder does not count;
- no Python file outside names the folder on a line with `sys.path`,
  `PYTHONPATH` or `addsitedir` or in a string that opens with a file or module
  of it (`"examples/app.py"`, `"examples.app"`), and no test file or `conftest.py` names it as a
  path or pattern, a dotted module name (also one built from parts), a whole
  string or in a shell command;
- no setting names it in the `pytest.toml`, `.pytest.toml`, `pytest.ini`,
  `.pytest.ini`, `tox.ini`, `pyproject.toml` or `setup.cfg` of a folder above
  it or above a test file, nor does the `setup.py` ship it. Linter settings,
  exclusions, dependency sets and descriptions do not count. A
  `--doctest-glob` setting counts, whatever it names;
- the run read every Python source it discovered.

If any of them fails, the file stays production code.

When the adapter cannot classify, it emits one of the `static_limit_kind`
values defined in RIPR-SPEC-0026:

- `dynamic_dispatch` (e.g., `getattr(obj, name)(...)` or mapping lookups such as `dict[key]` followed by invocation)
- `metaprogramming` (e.g., `class ...(metaclass=...)`, a class-creating
  `type(name, bases, namespace)` call, or `__getattr__` indirection). A
  one-argument `type(x)` only reads the class of `x` (`type(x).__name__`,
  `type(x) is int`) and is not a limit; a `type(...)` call with any other
  argument list, a starred argument, a call left open on the line, or a call
  of its result (`type(x)(...)`) keeps the limit
- `missing_import_graph` (the symbol is imported from a module the
  adapter cannot resolve syntactically, or the changed line uses dynamic import
  syntax such as `importlib.import_module(...)` / `__import__(...)`)
- `decorator_indirection` (the decorator changes the call semantics in a
  way the syntax-first adapter cannot follow; simple route decorators such as
  `@app.get(...)`, `@api.post(...)`, or `@router.api_route(...)` may be treated
  as static route metadata when the changed behavior itself is a supported
  repair shape; `functools.lru_cache` (bare or called with arguments), and
  bare `functools.cache` / `functools.cached_property`, including the same
  names qualified as `functools.*`, are not this limit when they bind from
  `functools`; Django template-library registrations `register.filter`,
  `register.simple_tag`, `register.simple_block_tag` and `register.tag`, bare
  or called, and `register.inclusion_tag(...)` in its call form only (bare
  `@register.inclusion_tag` takes the function as the template name and binds
  Django's inner decorator), are not this limit on a module-level function
  bound once whose own `def` carries the registration with only literal call
  arguments (a function argument such as `@register.filter(replace)` returns
  that function, which wraps the owner), when `register` is bound once to `template.Library()` from
  `from django import template` or to `Library()` from
  `from django.template import Library`, because they return the function
  unchanged (#18099). A pydantic validator (`field_validator`,
  `model_validator`, `validator`, `root_validator` on a method of a top-level
  class, the decorator bound once by an unaliased `from pydantic import` /
  `from pydantic.v1 import` or spelled `pydantic.<name>` after `import
  pydantic`, and the class deriving from pydantic's `BaseModel` directly or
  through at most four same-module classes) keeps the limit, is reached by a
  test that builds that exact model (`Model(...)` or a validating class method
  such as `Model.model_validate(...)`) as `constructor_call` reach evidence,
  and names the model-construction next step; a lookalike decorator or a
  model of unestablished ancestry gets neither, and construction of a subclass
  that inherits the validator is not yet read as reach; a view or permission decorator (`login_required`, `*_required`,
  `require_*`, `csrf_protect`, `authorize`, `admins_only` and similar) keeps
  the limit and names a request-client next step with an allowed and a
  rejected caller, and an exemption decorator (`csrf_exempt`,
  `login_not_required`, `*_exempt`, `*_not_required`) keeps the limit and
  names a request that the relaxed check would otherwise reject, instead of
  calling the undecorated function). A deleted decorator line of a function or method that lives
  on is a base-side (`base_deleted`) record on that owner and always takes
  this limit, whatever decorators the owner keeps and whatever its tests
  assert; it earns no exposure credit. Its multi-line continuation lines are
  not records of their own, and a decorator deleted together with its `def`
  belongs to no owner. Class decorators are not covered (#18097)
- `mocked_module` (e.g., `@patch(...)`, `patch.object(...)` (#4565) or `monkeypatch.setattr(...)`
  observed at the related-test call site). A related test whose every mock
  site is a single-line literal dotted target that replaces nothing the owner
  runs is not this limit for that owner (#9098, #21999). The owner must be an
  undecorated top-level function that runs only code of its own file: every
  call in it, and in the functions of that file it names, is of such a
  function, of a value builtin or of a method of the built-in values
  (`strip`, `join`, `append`; not `format` or `encode`), and it reads no other
  attribute and no imported name. The names those functions read, `except`
  types included, are then
  everything a patch could change under the owner, so no segment of a target
  may be one of them. `setattr(demo, "greet", ...)` is not this limit for a
  `demo.apnumber` that never reads `greet`; a patch of `apnumber`, of a
  function or constant it reads, or of a builtin it calls (`demo.str`) is.
  All of this holds for the file before the edit too, because a patch of
  `suffix` hides `return suffix()` -> `return "th"`; an earlier version that
  cannot be rebuilt keeps the limit.
  The last segment may also not be a dunder (`__code__`), nor a name the test
  finds the owner through (a segment of its module, of the call's receiver or
  of the import behind it), and the call may not go through a local or a
  fixture.
  The values the owner works on are literals too: the test calls the owner by name
  with literal arguments, defaults are literals, and a module variable it reads
  is bound once, at the top level, to an immutable literal. Any other value can
  bring another file's code along, as in `map(fs, [x])` or `t[x]`.
  The test's own check may read the patched name, as in
  `assert words(10) == demo.greet()`, so the owner's answer must stand beside
  literals only: each expression that holds it is made of the answer, literals,
  value builtins and their methods, pytest's `approx` and the value checks of
  `unittest.TestCase`. A local may carry it. The test spells the owner one way:
  beside `demo.words(10)`, a call of `other.words(0)` is another function. From the first patch until the
  answer is last read, the test may only set up more patches, mocks, locals and
  functions from values that run no code, or stand in a patch's `with`,
  `pytest.raises`, `self.assertRaises` or `self.subTest()`: any other code may
  skip the test on the patched name. `new_callable`, `**options`, an assertion
  message that runs code and a dotted name that may be a property count as such
  code, and so does patching an attribute of a local, which reads it. An error
  frame closes last, so nothing else may follow the answer inside it. What runs
  before the first patch is free. Not read: the import a second patch's string
  target causes, a builtin the test file redefines, and what kind of object an
  imported name or a test parameter holds.
  The substitution then cannot stand in for the owner. An owner that leaves
  its file keeps this limit, because code there may reach the patched name.
  Non-literal or concatenated targets, `patch.dict`, `patch.multiple`,
  `monkeypatch.setitem`/`delattr`, a patch decorator and an unread owner
  stay this limit
- `opaque_custom_assertion_helper` (e.g., a related test observes the changed
  owner only through an `assert_*(...)` helper body the adapter does not
  inspect; a same-file helper that is only `assert` statements, called with
  literal arguments from a plain test, is not this limit: see the helper
  inlining amendment below)
- `property_based_test` (e.g., a related test uses Hypothesis `@given(...)`
  generated inputs whose concrete discriminator coverage is not statically
  known). It is also the limit for a registered generated Hypothesis
  state-machine test (#10761): a changed owner with no related test that the
  class of a module-level `Name = Machine.TestCase` registration calls (a call
  the related-test matching accepts, in a test file whose imports reach the
  owner module) reads `static_unknown`, and the limit names the registration,
  the machine class and the test file. `Machine` must be a top-level class
  whose only base is `RuleBasedStateMachine` resolved through a top-level
  import of `hypothesis.stateful` (`from hypothesis.stateful import ...`, an
  `as` alias, `import hypothesis.stateful as m` or `from hypothesis import
  stateful`), with no decorator, keyword or class-body `TestCase`; the
  registration, machine and import names are each bound once at module level.
  The registration name starts with `Test` (pytest's default class pattern;
  another name keeps the prior reading even where a unittest runner would
  collect it), and no top-level statement or the class body writes
  `__test__` on the registration or the machine. The owner is matched by the
  name the machine class spells, so a renamed import (`import increment as
  inc`) keeps the prior reading. Collection settings (`collect_ignore`,
  `python_files`, `python_classes`) are not read (accepted: the limit only
  withdraws a confident claim).
  The generated test runs rules ripr does not analyze, so the limit grants no
  relation, oracle credit or repair card and names no rule, invariant, input
  or pytest node id. Any other shape, a comment or string mention, a machine
  that does not name the owner, `run_state_machine_as_test(...)` in a plain
  test, and an owner with an ordinary related test keep their prior reading.
- `unresolved_pytest_fixture` (e.g., a related pytest test uses fixture-sourced
  input or expected values whose concrete discriminator coverage is not
  statically known)
- `unsupported_syntax`
- `python_transitive_reach_unresolved` (RIPR-SPEC-0201: a test constructs or
  calls into the owner's class and a bounded same-class `self.` / `cls.` path
  may reach the changed method; classification stays `no_static_path`. Also a
  changed top-level function whose caller walk a bound stopped with no test
  related, #18927; that finding is `static_unknown`)

## Canonical Gap Identity

For non-static-limit Python preview findings, the adapter emits an optional
canonical gap identity that avoids line-number-only matching:

```text
gap:python:<normalized/path.py>:<owner_path>:<behavior_kind>:<probe_kind>:<normalized_discriminator>
```

The identity parts are also available as a structured `canonical_gap` object in
JSON output. `behavior_kind` is derived from the Python probe family, such as
`predicate_boundary`, `return_value`, `exception_path`, `field_value`, or
`call_or_output_effect`. `normalized_discriminator` is syntax-derived from the
changed predicate, return expression, raised exception, field assignment, or
call/output text after whitespace and punctuation normalization.

Static-limit findings keep their named `static_limit_kind` and may omit
`canonical_gap_id` until the repair-routing lane adds typed non-actionable
gap-state projection. This prevents dynamic or unsupported Python cases from
being mistaken for bounded repair work before repair cards and stop reasons
exist.

## Python RIPR Evidence

For non-static-limit findings, the adapter must express the same RIPR evidence
spine as other languages:

- reachability: related Python tests, direct calls, import-alias calls, or
  conservative proximity links
- infection: the changed Python behavior family, such as predicate, return
  value, exception path, field/object state, or call/output effect
- propagation: whether the changed behavior is already at an output boundary,
  can flow through an exception/control boundary, or can only weakly propagate
  through unresolved control, object, or side-effect flow
- revealability: the strongest extracted pytest or unittest oracle and whether
  it discriminates the changed behavior. A strong oracle is credited as
  discriminating â€” and the finding classified `exposed` â€” only when its
  assertion observes the changed sink: it must reference the changed owner (by
  name or import alias) or a changed-sink identifier/literal from the changed
  line. A strong oracle that reaches the owner but observes a *different* value
  (for example a wrapper's return value rather than the changed boundary)
  downgrades to `weakly_exposed` with a typed reason. Reach plus a strong oracle
  alone must not credit `exposed`, or the classification degrades into coverage.

An edit that only swaps `==` for `is`, or `!=` for `is not`, in either
direction, is not `exposed` when every value the strong calls show that equals
the other operand is the same object (#20843). That holds for a builtin type
against `type(value)`, or against an unrebound parameter for which every strong
call spells a builtin type (`f(int)`); any other value may bring its own
equality, as `numpy.dtype("float64") == float` does. It holds for a name bound once to `object()`, a member of a plain
`Enum` of the owner's file, also through one local (`YEARS = Unit.YEARS`), a
flag of `A, B, C = range(3)`, and a string of at most one Latin-1 character
that is read from another string. CPython shares the character `text[0]`,
`text.split(":")[0]` or `chr(97)` gives, not one that `text.lower()`,
`text.replace(..)`, `str(5)` or an f-string builds. An element of a parameter
counts when every strong call binds it to a display of literals.
It holds for a name-like or one-character string or an int from -5 to 256
against an unrebound parameter that every strong call binds to a literal.
The rules that read what the tests pass apply only when direct calls are the
only way a test reaches the owner, or a function of its module hands its own
parameter on (`return f(t)`): a test of `g`, which returns
`f(text.lower())`, may pass a value no direct call shows. The finding is
`weakly_exposed`, names no input and carries no repair card, since no ordinary
input tells the two spellings apart. Two plain names, a longer computed
string, `LIMIT = 1000`, an `IntEnum`, a class with its own `__eq__`, a display
and a call the reader cannot place keep their verdict. So does a string or int
literal when the pytest configuration holds a `filterwarnings` entry that
starts with `error`, passes `-W`, or is not read whole: the `SyntaxWarning` of
`x is "text"` may then fail every test. `None`, `True` and `False` are not
read here.

A changed relational predicate (`<`, `<=`, `>`, `>=`) additionally follows the
Rust activation boundary rule. When a strong related test calls the owner with
at least one literal argument, `exposed` requires one of those calls to bind
both comparison operands to equal values: each operand is a literal or an owner
parameter bound to a literal argument or literal default (positional, keyword,
import-alias, and method calls after `self`). A call whose result no strong
assertion of its test reads is not one of those calls (#18243): a bare call
statement (`cache.expire(3, 3)`), a call bound to plain names no other line
of the test mentions, and a call inside a weaker assertion
(`assertIsNotNone(cache.expire(3, 3))`) place the boundary input without
observing what the owner returns there. Only statements of the test body
itself are read this way: a call nested in a `with pytest.raises(...)`, a
loop or another block, and any other statement shape, keeps the call.
A bound name whose every other line only repeats what all results of the owner
have in common is not read either (#20311). `assert r is not None` (or
`!= None`) says nothing once every `return` holds a literal, an f-string or a
display; `assert r` once each of those is also true
whatever its operands hold; `assert isinstance(r, T)` once all of them have one
builtin type; and the `assertIsNotNone`, `assertTrue` and `assertIsInstance`
forms likewise. The owner must return at its end, carry no decorator other
than `staticmethod` or `classmethod`, and hold no `yield`. From its first `if`
on it may hold only `if`, `pass` and `return` over names, constants, displays,
comparisons and plain f-strings: a branch that may raise (a `raise`, an
`assert`, a call, a subscript, an attribute or arithmetic) is noticed by every
one of these reads, and by a `print`, so it keeps them. A `return` of
a name, a call or `None` keeps the read, since the check may then tell the two
branches apart. `print(...)` of the result is not a read unless the test takes
a fixture or names a capture of the output. An autouse fixture that captures
it is not looked for. An assertion with a failure
message, and a boundary call written inside such a message, keep the call.
Literal owner arguments, and the
boundary equality when observed, are recorded in `observed_values`. Otherwise
the finding fails closed to `weakly_exposed` and the infection stage reads
`weak`. A rewrite that keeps the predicate true on exactly the same integers
(`amount >= 100` -> `amount > 99`, one comparison of a name against an
integer literal, the rest of the condition unchanged) changes no behavior,
so a test must notice a wrong version of the new line. Python's mutation
tool shifts a number literal up by one (mutmut `n` -> `n + 1`), and for
`v > C` and `v <= C` (and their mirrors) that shifted bound first differs
at `v == C + 1`. There `exposed` also needs a strong call that places the
name at `C + 1`; otherwise the finding is `weakly_exposed`, and names
`v == C + 1` only when all relevant calls can be placed (#10842). `v >= C` and `v < C`
shift onto the equality point and need no further row. A behavior change
keeps the equality rule, because the equality row notices the edit itself
(RIPR-SPEC-0238 example 39). A moved numeric constant is the exception
(#18250): when the old and the new line are each one comparison of the same
operand against a plain decimal literal and the literals differ (`score >= 70`
-> `score >= 71`, with or without an operator edit), the two versions differ
only on the inputs between the constants, so `exposed` needs a strong call
whose value for that operand the old and the new comparison treat
differently (`score == 70`; `score == 71` gives the same result under both).
Otherwise the finding is `weakly_exposed` and names a separating value: the
old or the new constant when one separates, else the midpoint (`score > 70`
-> `score >= 71` differs only strictly between them). Literals of more than
15 digits, and operands that are not plain decimal literals, keep the
equality rule. A strict comparison in an arm the change inserts is the other
exception (#21929, below). When every relevant strong call can be placed and
none witnesses the boundary, the boundary is named as the missing discriminator
(`amount == threshold`, with the observed
operand values in its reason). A resolved boundary witness remains valid even
if another call cannot be placed. If no witness is resolved, an unreadable
call or an operand ripr cannot bind (an attribute such
as `item.on_hand`, a computed `len(name)`, a comprehension local, or a line
with several comparisons) never counts as observed, and such a boundary is not
named as a typed repair target: the test input may already sit on it at runtime
(`reserve(Item("a", 3), 3)`), so the finding states the unresolved operand
instead of producing a repair card. A module-scope name bound once to a scalar
literal (`DISCOUNT_THRESHOLD = 10_000`) resolves like a literal operand, the
way the Rust and TypeScript adapters resolve a same-file constant; the missing
discriminator keeps the name (`amount == DISCOUNT_THRESHOLD`) and its reason
names the value and declaring line. A test argument that names the constant,
imported from the owner's module (`discounted_total(DISCOUNT_THRESHOLD)` or
`pricing.DISCOUNT_THRESHOLD`), binds to that value unless the test's own scope
or its module binds that name again. The name stays unresolved when anything
can rebind it: a second module-scope binding (including inside
`if`/`try`/`for`/`with`), a `global` declaration or walrus target anywhere in
the module, a star import, a module-scope `match`, a dynamic
namespace writer in code (`exec`, `eval`, `globals`, `vars`, `locals`,
`setattr`, `__setattr__`, `delattr`, `reload`, `patch`, `sys.modules`,
`__dict__`), whether called, named in an f-string, or named as a
whitespace-free string such as `getattr(m, "exec")` (a word in a comment or in
prose, like a docstring saying "env vars", is not a writer, #10979; nor is
`__dict__` or `vars(name)` as the whole operand of a `**` unpacking, such as
`f(**ops.__dict__)` or `{**vars(ops)}`, which copies the attributes into a new
mapping and binds nothing, #17645; a module
the lexer rejects falls back to the whole-text scan; for the names a
`parametrize` decorator reads at import, that is the `pytest` root, a `@cases` name and
argnames, a writer inside the body of a `test*` function or a `test*` method of a
`Test*` class is not counted because it runs after every decorator, while module
scope, class bodies, helpers, fixtures and decorator arguments still count, and a
test function named outside its own `def` keeps the whole-module scan; constants,
object and table bindings read at call time keep it too, #11018),
a non-literal value, a parameter or local binding
of the same name in the owner, a nested `def`/`class`/`lambda` in the owner,
or a related test file that assigns the attribute (`pricing.DISCOUNT_THRESHOLD
= 5`). A call inside a `@pytest.mark.parametrize` (or `@mark.parametrize`)
test whose argument is a
parametrize argname (`bulk_discount(quantity)`) expands into one call per
generated case, binding each case's literal argvalue (#4559). Cases are
recorded only when statically certain: string or list/tuple argnames, a
list/tuple argvalues literal with rows of the right arity (`pytest.param(...)`
unwrapped), stacked decorators as a product of at most 256 cases. A
single-name list/tuple argnames takes tuple rows, as pytest unpacks them.
Another decorator named `parametrize` (a plugin or project helper) records
no cases; the mark is read through imports and module names as
RIPR-SPEC-0238 L8 describes, and a mark whose root that read cannot pin to
pytest records none for the whole test (#10867). Argvalues named by a variable,
`indirect=`, starred rows, a unittest method (pytest does not parametrize it)
and an argname the test body may rebind leave the call unresolved.
A `pytest.param` row permits `id=` and recognized `marks=`. The reader omits
unconditional skips and condition-free expected failures without a `raises=`
constraint. If no rows remain, the table is unread (#17845).

Pytest can ignore expected failures with `--runxfail`, and then runs an omitted
row like any other. The rows that run are read either way: one that reaches the
edit earns its credit, and without one the finding stays weak (#21977). When
project options could enable the flag, or a `conftest.py` above the test may set
it (`config.option.runxfail = True`, `args.append("--runxfail")`), a table that
omitted such a row may have more inputs, so a boundary finding says so and names
no missing input (#19032). A comment, a docstring or a read of the option does
not count. The reader cannot see the invocation's command line,
`PYTEST_ADDOPTS` or an external plugin's settings. If those enable the flag, a
row that can fail the run may be absent from the reported inputs.

A test whose first statement after
a docstring unpacks one argname (`quantity, rate = case`, alone on its lines)
reads as parametrized by the target names, each case's row split by arity,
and the unpack is not a rebinding (#10832). Every row must be a tuple of
scalar literals (a bare target also takes a scalar literal) and every
decorator a pytest mark; a list row (mutable, so a fixture may change it), a
row naming a value (which may shadow the owner), a row of another arity, a
target that is another parameter, and a later statement that names the
argname or rebinds a target keep the argname's cases as they are. A rebinding is read from the
parsed test body: any assignment, tuple, loop, `with` or `except` target, an
import or `del` of the argname drops it from the cases, and a nested `def` or
`class`, a `match` or a star import drops all cases. Any `lambda` in the test,
or a comprehension whose `for` target names the argname, also leaves the call
unresolved. A call whose whole argument list is `*argname` (`f(*args)`) is one
written-out call per case (#20516): the items of the case's list or tuple
display bind in order as arguments. The items are module-scope text, so a test
local gives them no value. The test body must name the argname only there; a
case with a starred item or any other value leaves that call unread.
Where such rows still leave the boundary unplaced (a parameter the owner
changes first, an owner that calls itself), the finding fails closed like one
with an unread input.
Such rows are not taken for every call when another test runs the owner in a
way they do not show (#21949): a caller that a test with a strong assertion calls,
a test helper module that such a test uses, a test that names the owner without
calling it there (`run = pick`), or a setup hook, a fixture or other code outside
the test functions that names the owner. Rows like direct calls that never reach
the changed line keep it `weakly_exposed` beside
such a test. The finding then names that way and no missing input, and carries
no repair card: ripr does not read which inputs the test passes. A caller that
only forwards its arguments is read as calls of the owner.
When no strong related call binds a literal
argument, static evidence cannot see the activating input either way. If a
strong related test does make a recognized owner call but passes its inputs in
a form the reader cannot read (another `*args` unpack, or a bare name it cannot bind
such as a reassigned test local, a fixture, or a parametrize argname whose
table is named by a variable or whose rows name values), that call is
not established to reach the changed boundary: the finding fails closed to
`weakly_exposed`, says why no call reaches the boundary, and names no missing
discriminator, because the unread input may already sit on the boundary
(#15287). A comment after an `if`, `elif` or `while` header is no part of the
condition read here (#23458). When the calls the reader recognizes pass only expressions it does
not evaluate (a constructor call such as `td(seconds=0.12)`, a function call,
a dict display), no input is placed at the boundary either: the finding fails
closed the same way, and its reason quotes one such call (#18095; a related
test whose input could not be read was credited `exposed` on a real Django
app although its suite passed on the edit). The oracle verdict stands, with a
`boundary_activation_unresolved` evidence line naming the limitation, when a
recognized call did give the reader something to judge (a list display with
readable elements, which the loop-selector and identity rules weigh, when no
compared parameter of that call is left unread, or comparison operands that
all resolve, such as a parameter's literal default),
and when no strong related test makes a recognized owner call at all (an
implicit dunder such as `__bool__`, a construct-call `Owner()(...)`); an
operand the owner rebinds keeps the same limitation. A constructor dunder
(`__init__`, `__post_init__`) whose strong related tests build its class is
not such a case: when the constructor rows cannot read what those builds
pass (a base class other than `object` or a class of the module holding
only undecorated, non-dunder methods with no defaults or computed
annotations that nothing else in the module spells, a body that replaces the input or rebinds its receiver, such as `import defaults as self` (#20167), a factory, subclass or setup-side build), the
finding fails closed the same way and says the inputs of those builds could
not be read (#19864; before, it kept the oracle verdict, and a test whose
inputs never reached the boundary read `exposed`). A dataclass field that
the class body binds again only to literals keeps its place among the
inputs with an unknown default: a build that passes it is read, and one
that leaves it out is an unread input (#19864 option 2). A store in `__init__`
that the body never reads does not make the inputs unreadable: when the
changed line compares parameters, or fields stored unchanged from a
parameter before anything reads them, with no call, subscript, `in` or local
computed in the body, the call's own arguments are read whether `self.ttl = ttl` stands before the
check or after it, and beside `self.items = []`. A body that reads any other
stored field as `self.<name>` (`if self.strict: ...`), and a check that holds
one of those forms, still fail closed (#21868). So does a body where some
comparison is not by itself the whole test of a top-level `if` or `while`
(`if strict and ttl < 0`, `"a" if ttl < 0 else "b"`, a check inside another
block or an `elif`), since the call on the boundary may not run it or the test
may not look at what it decides; an edit whose old line was not such a check by
itself (`strict and ttl < 0`, `not ttl == 0`, an `elif`) or read a stored field
the new line does not (`self.n == 1` to `ttl == 1`); and a body that
returns or defines a function. One rebinding is read
through: when the owner's first statement is `name = float(name)` or
`name = int(name)`, it is the only binding of that parameter, and every strong
call binds it to a numeric literal the conversion leaves equal (integers for
`int`; finite floats and integers within 2**53 for `float`, or a larger integer when
the other operand is a literal below 2**53, which rounding can never reach),
the call's literal is the compared value (#15287). An operand the owner
rebinds in any other way still keeps the limitation, unless the tests also
pass unread inputs as above, which fail closed.

An `if` or `elif` the change inserts with its whole body, whose one comparison
is `<` or `>`, is not witnessed at its boundary (#21929): with
`if v < 0: return 0` inserted, `v == 0` runs the code it ran before. The arm is
inserted whole when all of this holds:

- the header is one line that holds only the condition, and it and every body
  line are added without an old counterpart (a removed comment is none), in a
  function that was there before;
- no line of a following `elif` or `else` was added, or the rest of the chain
  is all new and has no `else`;
- the change removed no code where the arm stands, other than a line that
  became another code line and that picks nothing by comparing (no `<`, `>`,
  conditional expression, `min`, `max` or `abs`);
- in that function, no removed line is repeated in the body, and no removed
  `<` or `>` comparison over a name of the condition is gone.

The comparison is the whole condition or an operand of its `and` / `or`. There
`exposed` needs a strong call for which all of this holds:

- the whole condition is true;
- every condition decided before the header lets the call through. A check that
  only raises (`if not isinstance(v, int): raise ...`, `assert`) is passed by a
  call in a test that expects no exception. In a test that expects one, a
  statement above the header that may raise leaves the call unread, unless
  `match=` names text that the inserted body has and the rest of the function
  lacks;
- the result shows the body. The body returns, raises or yields, or it
  changes a name, attribute or constant-key item that a later `return`, `raise`,
  condition or loop reads, directly or through what is computed from it. A value
  that is only printed or logged, or bound again before it is read, does not
  show. A branch or handler that reads it counts whether or not the call takes
  it. A handler starts from what held before any statement of the `try` body
  that may fail, so not from before a constant it binds first. A `finally` that
  changes an object already returned or an exception passes through on the way
  to an outer handler is not followed, nor is what a nested function changes
  through `nonlocal` or when it is called for no result. A `raise` in a `try`
  body may pass its handlers. An `assert` that holds shows nothing, so an
  added one shows only to a call in a block whose `match=` names its message, and
  a later one that reads the value does not show. A `with` body is taken to finish. A
  body that leaves an attribute changed (`self.total = 0`) shows in a test that
  asserts on the call's result and, from the call on, on that attribute
  (`assert cart.total == 0`);
- the new and the old result are not computed to be equal. They are computed
  when the body is one `return` or one assignment and a `return` stands right
  below the arm, for numbers and strings. Two `return`s spelled alike are
  equal, and so are `return []` and a `return items` that was passed no item. Results that are not computed (`return sum(items)`, a later
  `if` that returns the same) are taken to differ, so a guard that repeats what
  the old code did in such a way still earns `exposed`.

Otherwise the finding is `weakly_exposed` and names the nearest integer past
the bound for which the whole condition holds, that gets to the arm and is not
computed to return the old value (`v == -1`), or the condition itself when
neither operand is a number (`a < b`), when a part of it is not read, or when a
call whose result is asserted already passes that value. An arm whose body the result does not show (a
log line, a nested `if` that may do nothing), or a call that is not read, names
no input. The equality rule still applies to an inclusive comparison in a
wholly new arm, a strict guard around old code, a comparison under `not`, a
condition over several lines, a guard in a loop, `except`, `finally` or `match`
body, and an `async def` owner. The strict rule also leaves out an operand
the owner rebinds above the guard and a call that passes no argument for it.

For an inclusive comparison around old code, equality enters the arm and
runs that code as before (#22074). A single-line `if` or `elif` comparing
a parameter with a numeric bound using `<=` or `>=`, in either order, needs
an observed call at the bound and a second one that skips the body. The
change must move whole statements removed at this edit into the arm, or
replace `else:` with `elif` over the entire retained suite. Adjacent
edits can share the same diff block. A later edit to the old `else` body
means the suite changed. Both calls must reach the header.
An earlier branch can take the nearest input outside the bound. The same
search as for a new strict arm then looks farther. A wrapped guard needs
positive evidence that the requested input reaches it. A later call can
supply the other arguments when an earlier call misses the header. A
simple return in an `elif`, in an `else` or after the chain can give
the old result. So can a local assigned immediately before the guard or
on the other path and returned after the chain. Skip those inputs too.
A discarded result supplies neither input. A call in an assertion
message, such as `pick(6)` in `assert pick(5) == "a", pick(6)`,
is evaluated only if the assertion fails and supplies no input either.
A unittest comparison reads its operands, even when its message includes
another call. Selecting one element of a literal tuple or list at a fixed
index does not observe the other elements.

For `if n <= 5:`, a test only at 5 leaves the header `weakly_exposed` and
the request names `n == 6`. A test only at 6 leaves `n == 5`. When both are
missing, one request names `n == 5 and 6, one assertion each`. Any observed
call past 5 that reaches the condition and can distinguish the change
supplies the second input. An unread call can withhold the request.
If a truthiness check already covers the missing input and an exact
assertion covers the other, the header stays weak. The advice points to
the existing check, including when the two checks live in separate tests.
The exact check can call a function that simply forwards its arguments
and returns the result. A discarded call or a function that substitutes
a constant does not supply the other input.

A rebinding that no read call can run does not count (#18203): when every
store of the operand in the parsed owner sits in the body of a top-level `if`
with no `else` or `elif` whose test is one comparison of another parameter
with a literal (`if unit == "K": n = n // 1024`), that parameter is never
stored, and every strong call binds it to a literal for which the comparison
is false, the operand keeps the call's value on every call and is placed like
an unrebound parameter. An owner with a `match`, `try`, import, `del`, nested
`def` or `class`, `global` or `nonlocal` statement, a call that takes the
guard, or a parameter value that is not a readable literal keeps the
limitation.

A rebinding below the changed condition does not count either (#20255): when
the owner's first statement below any docstring is an `if` and the changed line
belongs to its condition (`if value <= floor: value = floor`), the comparison
read the call's argument. Any statement above it keeps the limitation, because
it may leave, raise or change the other operand, except the guards below. So does a condition that holds
anything but names, constants, attributes, operators, comparisons, subscripts,
tuple, list or set displays and calls: a walrus binds, and a lambda or a
comprehension may read the operand later.

Guards above such a condition are followed call by call (#20517). The changed
line is then the whole one-line header of an `if` in the owner body or of an
`elif` (or an `if` that is all of an `else` arm) in its chain, the edit changes one comparison of it, and any other
operand joined to that comparison by `and` is unchanged. Above it the owner may
hold a docstring, plain imports that bind no parameter name, `if`
statements without `else` or `elif`, and statements that change nothing the
conditions read (#22392): an expression, or an assignment to one local that is
no parameter and that no condition up to the changed one names. Its value may
call only `print`, builtins that refuse a value only for its type (`len`,
`str`, `list`, not `int`), and the methods of a logger (`logger.info`,
`self.log.debug`), and may add, subtract and multiply, but not divide, look up a
key, `await` or bind a name. A call gets to the comparison when each
condition above and each unchanged operand has a known result from the call's
literal arguments that lets it through: a comparison with one operator, `is None`, `is not None`, the truth
of a number, a boolean or `None`, `not`, `and`, `or`, or `math.isfinite`,
`math.isnan` or `math.isinf` of a number, where `math` is only ever the plain
import and no related test names the function. A call for which a guard ending in
`return` or `raise` holds, one an earlier arm of the chain takes, and one for
which an unchanged operand is false are not decided by the comparison, so they are
neither witnesses nor observed values. The calls that do are placed like an
unrebound parameter's. A call with a result that is not known is an unread call: it is no witness, and no missing input is named beside
it. When every strong call the reader recognizes is read and known not to get
there, the boundary is missing. A missing boundary names the equal operands as the input to add only
when the edit keeps both operands and one of the calls would get to the
comparison with them equal, because a guard may send exactly that input away.
When a guard that does not leave holds for a call (`if n is None: n = LIMIT`),
when no call is known to get there and one may, or when the edit's two comparisons agree
where their unchanged operands are equal (`n == 5` to `n >= 5`), the limitation stays.
A call that gets there and gives the two comparisons different results with
unequal numbers or strings (`n < 5` to `n >= 5`, also as the whole header
(#22123) or when the edit rewrites an operand) is a witness too when a strong
assertion reads it: the call is the only owner call of that assertion or of the
test, the assertion is an `assert` whose every `and` operand is one `==` or `is`
comparison of two different texts or an `==` chain of owner calls and at least
one literal, the assertion is `self.assertEqual` or a typed sibling on two
different texts, or the call's result is bound to a name the assertion mentions.
An equality that holds several owner calls must make them all on one side and
keep their results apart: each is a whole item of a tuple or list, or a whole
value of a dict whose keys are different string literals. `f(9) + f(3) == 5`
still holds when the two results trade places, so it reads neither. A check of
the raised error (`pytest.raises`, `self.assertRaises`,
`self.assertRaisesRegex`) whose whole body is the call reads it too when one
side of the changed `if`, at the top of the function's body, always ends in a
`raise`, the test names that class, `Exception` or `BaseException`, and the
other side holds no `raise` or `assert`. When the check reads the message, the
other side may call only builtins such as `int` and `len` (`max` and `min` only
of two or more arguments, since they have a message for one empty argument),
with no keyword argument and no string literal, and may pass `int` and `float`
only numbers, since their error quotes the text they are given. The same holds
for the key of a lookup (`table[key]`, `table[key] += 1`, `del table[key]`) when
the test names `KeyError`, `LookupError`, `Exception` or `BaseException` outside
its strings. A
number is a written one, a comparison or `not`, the result of `abs`, `bool`,
`float`, `int`, `len`, `round` or `sum`, `max` or `min` of numbers, arithmetic,
`and`, `or` or a conditional expression over numbers, or a name that holds one:
a parameter the call or its default gives a number, `True` or `False`, a module
constant that is one, a local, or the variable of a loop or a comprehension over
`range` or over a parameter given a list of numbers that is otherwise only
measured, when no statement outside the raising side binds the name to anything
else. A name a nested `def` or `class` binds is another one unless it is read
there. Any value will do when no text can arrive:
outside the raising side the function writes no string, has no `try`, and reads
no attribute, no parameter given text and no name whose value is not known
(#22326). Otherwise the other side must
hold nothing but `return`, `pass`, assignments to names and `if`, over names,
literals, comparisons and their sums, differences and products, and the test
must name the raised class and none of `TypeError`, `NameError`,
`UnboundLocalError`, `Exception` and `BaseException`, which a name or an unlike
pair there may still raise. When the assertion also calls the owner, that name
must be compared with a constant by `==` or `is`, be bound to exactly the call
and appear nowhere else in the test. When several statements share the call's
line, each one that calls the owner must be a strong assertion that compares one
owner call directly. A call inside the failure message of an `assert` or of such
a `self.assert*` call is not read. When the edit rewrites an operand, a call
with the new operands equal is no witness if the old comparison, read with the
module constants as they are now, gives it the same result. A withheld repair
quotes an assertion that calls the owner on the boundary, or where a moved bound
gives the two versions different results. Beside a call the reader cannot see, a
call on the boundary counts only when a strong assertion reads it in that sense.

A condition that is exactly one `<`, `<=`, `>` or `>=` between `len(name)` and
an integer literal is placed by the number of items each strong call passes
(#20255). The name is a parameter, or a local bound once as an earlier
statement of the owner body to a same-length copy of one: a comprehension with
one loop and no filter, `list(p)`, `tuple(p)` or `sorted(p)`. The call's
argument must be a list or tuple display without a starred item, or a plain
string literal. A parametrize row's list counts only when the test body names
its argname once. A call in a test that holds a `with` or `try`
block or a `raises` check is read only when nothing above the condition can
raise: a docstring, a readable length condition, a constant or an empty
display bound to a name, `n = len(p)`, a plain, `str`, `list` or `tuple` copy,
or a line that only reports (#22262): a `print`, `logging.info` or a call on a
name the module binds once to `logging.getLogger(...)`, with constants, names,
`len(p)` and f-strings of these. An argument whose own string conversion raises
is not told apart. Below the condition `len(p)` there may raise. Every mention of the name up to the condition must be `len`,
one of those copies, a subscript read, a loop or comprehension iterable, or a
truth test, so nothing the owner does can change the length first. One statement
of the owner body may fill in a missing value (#22304): `if p is None: p = []`,
with a list or tuple of constants, a string, `list()` or `tuple()`, or, when
the value is empty, `if not p: p = []` or `p = p or []`. A list the call passes
keeps its length there, and the statement cannot raise. `None` gets the length
of the value filled in, unless a statement above names the parameter, where
`None` may raise. A `None` that raises is no call that stays out when a step
between the statement and the condition reads the value and may raise
(`p[0]`). A call that gets the value filled in tells nothing where an inserted
strict arm returns that same value and the old code returned the parameter. The name in a string or a
trailing comment there is not told apart from a use and refuses too. An
`async def` owner is not read. Only `if`
arms may enclose the condition. Each enclosing arm, each earlier arm of its
chain and each earlier `if` that returns or raises must test the same length
(`not items`, `len(items) == 1`), and a call one of them keeps from getting
there is no witness. An owner that can leave earlier in any other way (another
condition, an `else` or nested arm, an `assert`, a loop that returns) or that
yields is not read. On a changed line,
whose old condition must have the same shape over the same name, a call is a
witness when the two comparisons give its length different results. An added
condition needs the length at the bound, unless an earlier arm takes it, and one
that enters the new arm: the bound alone may never run it. A strict one inserted
with its whole body, whose result shows that body, needs only an entering
length whose new and old result are not computed to be equal (#21929). Any other added
condition may stand in front of old code, which a call that enters it runs as
before, so it also needs a length that reaches the condition and does not enter
(the bound of `<` and `>` is one). That last length is not asked for when the
whole arm or function is new, when no length stays out, or when a call already passes one in a test
that may expect an exception (a `with` or `try` block, or the word `raises`):
what that test pins is not read. When a step above the condition may raise, such
a test does not count if the code below the condition and outside its body plainly
cannot raise (it only returns, assigns or names literals and names, or tests a
length, or only reports). A call there whose length is not read, other than `None`, counts
as one, and so does a call asserted empty (`assert f(x) is None`,
`assert not f(x)`) where no condition, empty loop or uncalled function can keep
it from running. A skipped test counts for neither. Only that last length is waived: the bound and an entering
length always need a strong assertion. A condition is
added when its line is new or replaces `else:` or a line with no comparison,
colon, conditional expression, `len` or boolean operator (`return total`). Every length still
missing is named at once, so a strong assertion for each named length closes the
finding (#21998), except when a named length raises below a step that may raise
too (#22262): `len(items) == 5`, or, when both are missing,
`len(items) == 5 and 6, one assertion each`. None is named when a strong call passes an input the
reader cannot see, or code outside the tests names the owner. Any other shape
keeps the existing reading.

When the same diff also changes how the owner obtains that length (#22360),
the reader places each call at both conditions. For example, after replacing
`ys = xs[1:]` with `ys = list(xs)`, a two-item list gives length one to
`len(ys) > 1` and length two to `len(ys) > 2`. Both are false. The call
cannot witness this edit. A change to a `None` fill affects calls that use
the fill, while a passed list keeps its own length. If the diff removes
a helper's write to the default, the function or a builtin, the new
bindings cannot establish what the earlier call measured.

The two versions must bind the same parameter in the same owner. Alongside
the copies and fills above, a single leading assignment of `p[n:]` to the
measured name immediately before the condition can be read here. The start
must be a nonnegative integer literal. The call must reach both comparisons,
switch branches and have a direct equality assertion that distinguishes the
selected literal returns. Other assertions in the test must pass on the
same version. An unknown transformation on either side supplies no witness.
A decorator that may replace the test body or a decorated owner leaves the
call unplaced, even if the decorator has no readable name. A class decorator,
metaclass or later write to the method can replace the assertion that the
runner collects. A mark known to be inactive or a write to an unrelated class
attribute still leaves that assertion available. The same check excludes
a read before assignment, an unknown earlier comparison or a setup that can
raise. A print of a local count needs its earlier assignment. A logging call
can still prevent the comparison from running. Even a copy that appears to
preserve the length needs the original builtin on both versions. A leading
`ys = sorted(xs)` immediately before the guard can preserve a literal list
or tuple's length when all items are simple integers or all are strings.
A changed input has no single suggested boundary length. An unchanged length
mapping and path keep the ordinary comparison reading unless the two branches
can return the same literal. When Git leaves the old header under a different
function or the changed lines are unpaired, only the same owner's final
two-return condition over the same measured name can recover a comparison.

When a single edit adds a boolean parameter beside an unchanged length
comparison, the added flag can decide the result (#22359). For example,
`if len(xs) > 2 or strict:` changes the branch for `f([], True)`. A plain
function with two direct returns can earn credit from an exact equality
on a literal call when that assertion accepts exactly one return and its
companion assertions can pass on the same version. The reader checks the
length and the flag on that one call and reports both values, including
a defaulted flag. Either operand order works for
`and` and `or`, including matching parentheses, `bool(...)` and `not (...)`.
An unread input, a masked flag or a check that accepts both returns
supplies no witness. See `fixtures/python_length_operand_observed`.

A readable list display is not a placed input for a condition the reader cannot
split into two simple operands (#20275): one side is computed (`len(items) >= 5`
after `items.pop()`, `sum(items) >= 5`, `items[0] >= 5`), or it holds several
relational comparisons. Where the reading above does not place such a condition,
a list or tuple argument no longer counts as an input another rule judged: the
finding keeps the limitation the same condition over a scalar has, and names no
missing input. A length copied into a local first (`n = len(items)`) is not
covered and keeps the existing reading.

Such a call is a witness all the same when the function certainly gives
different results for it with the old and the new condition (#21980). ripr then
follows the function on the written arguments, once with each condition. It
reads `if`, `for`, plain assignments, `append`, `return` and `raise` over
integers, booleans, strings, `None` and lists of them, with the operators and
`len`, `sum`, `min`, `max` and `abs`. `evens([1, 2, 3]) == [2]` therefore
credits `item % 2 == 0` changed to `== 1`, and a list on which both conditions
end alike does not. The test must be able to pass on one of the two versions:
an assertion that fails on both, or another one of the same test that fails on
the version the first passes on, gives no witness. A named flag added beside a
length comparison keeps the reading of #22359. Anything else in the function gives no witness, and the
finding keeps the limitation above.

For a changed `if` or `elif len(sequence) == N` threshold, a single
`assert owner(*args) == expected` (either operand order) can establish an
observed boundary (#16974). A direct pytest row must supply exactly one
list or tuple argument inside the starred list or tuple, and a separate
literal expected string. The single-parameter function may test the sequence
directly, copy it with `list(items)`, or build `[str(item) for item in items]`.
The reader follows empty and exact-length guards to the selected return on
each side. A literal, index, plain f-string, concatenation or joined slice
can establish a result. One row whose expectation accepts exactly one side
is enough, including in a table with unresolved sibling values. Equal results
or an expectation that rejects both sides provide no witness. When only an
unresolved starred row or return could distinguish the change, the finding
records an unsupported-syntax limit.

The rows come only from the related test bodies, but the runner also executes
code around them. When a related test's file names the owner outside its test
functions (module scope, a class body, a `setUp` or `setup_method` hook, a
fixture or a helper: `V = check(0)`, `self.v = check(0)`), when that file's
outside code cannot be read, or when a related test requests a fixture that
calls the owner (a same-file or `conftest.py` fixture), a call there may sit on
the boundary while another test reads its value. The boundary is then not
established to be missed either: the finding stays `weakly_exposed`, the reason
names that code, and no missing discriminator or repair card is given (#18246).

A changed equality or inequality comparison (`n == 11` -> `n == 10`,
`n != 11` -> `n != 10`, the operator unchanged) follows the same rule with a
different witness: a strong related call counts only when the old and the new
comparison give it different results, because an input that satisfies both, or
neither, passes either way (#15287). An operand may be a slice of an owner
parameter with integer-literal bounds and no step (`tag[:4]`, `name[-3:]`),
read against a plain string-literal argument, a literal default or an
unrebound test-module constant. When a slice bound and its compared literal
move together (`tag[:4] != "musl"` -> `tag[:3] != "mus"`) no operand is
shared, so the missing discriminator is the pair itself,
`(tag[:3] == "mus") != (tag[:4] == "musl")`, and the reason lists the slice
values the calls produced. The pair is also the discriminator whenever an
operand is a slice, because two slices of one name are not independent
(`tag[:4] == "mus"` holds only where `tag[:3] == "mus"` does). A slice result
is read only when it is printable ASCII. A string with a backslash or quote,
a stepped or computed slice, a parameter the owner rebinds on either side of
the edit, and a call whose argument cannot be read leave the witness unknown,
and a `!=` finding reads `weakly_exposed`; a call that takes only a literal
default is read like any other. For `==`, a call whose old comparison cannot
be read keeps the earlier reading, where placing the new equality is the
witness. An operator flip (`==` -> `!=`), an identity test (`is`) and a `!=`
edit that also changes the text around the comparison (`n != 11 and on` ->
`n != 10 or on`) stay outside this gate.

For a direct multi-argument function or method call, a test cannot witness
a change if a straight-line setup or a supplied argument demonstrably raises
before entry (#16324). The generic reader checks candidate promotions for
absent names, division of literal numbers by zero, unhashable literal keys or
members, calls to names bound to noncallable literals, and arguments a parsed
fixed function signature rejects. It reclassifies
with the failing test set aside so a separate runnable assertion can still
supply the witness. Opaque arguments, loop-bound values, callbacks and fixture
paths retain the existing readers’ evidence. Existing negative findings retain
their boundary-specific explanation.

In literal pytest case tables, a demonstrably invalid `pytest.param(..., id=...)`
or a failed lookup in that expression prevents module collection. This includes
decorators inside eagerly defined helper classes. A function-local class is
deferred until the function runs. Defined values of unknown type, including
computed IDs, do not establish a collection failure. At module and class scope,
the reader follows the selected suite of a literal Boolean `if`, including its
`else`. Other modules retain their independent test evidence.

For an adjacent `>`/`>=` or `<`/`<=` while-bound edit with an unchanged
integer bound, a closed generator walk can resolve a rebound parameter. It
accepts only an owner consisting of the loop, whose body is `yield name`
followed by one unconditional `name -= 1` (descending) or `name += 1`
(ascending). Every strong call must bind a readable integer and occur in a
direct whole-list or whole-tuple equality against an integer-literal sequence.
The builtin constructor and imported free-function owner must retain their
identity. A near-side or equal input reaches the bound; a past-bound input
does not (#9733). Partial/lossy consumers such as `next` and `sum`, slices,
unobserved calls, assertion-message calls, nested calls, shadowed constructors,
and unsupported assertion shapes retain the unresolved limitation: potential
iteration alone does not establish observation of the changed final element.
Step-two, conditional, early-exit, pre-loop rebinding, other statements and
unreadable calls retain the existing unresolved boundary limitation. This is
not general loop evaluation.

For a Python `if` that gains an equality or inequality after `and`, the
boundary reader compares the whole old and new conditions on each known
strong call. It reads a single original equality with scalar operands that
retain their call values. The same check applies when `==` changes to `<=`
or `>=` on a parameter assigned in a leading `if` arm that every known
strong call skips. This path reads up to 8 KiB of the function through the
changed header and requires that every preceding statement is a skipped
`if` without an `else`. When both versions take the same branch for every
row, the finding is `weakly_exposed` and the missing discriminator asks for
inputs that give the predicates different results. A distinguishing call, an
unresolved call path or a rebinding that could execute leaves the existing
verdict in place (#18203).

A strong call is a boundary witness only when it is not shown to stay away
from the changed condition (#20271). The reader follows the `if` statements to
the changed line of a function or method that has no decorator other than
`staticmethod` or `classmethod` and does not run beyond the test calls. A call
is excluded when an enclosing condition keeps it out, an earlier arm of the
same chain takes it, or an earlier `if` arm that ends in `return` or `raise`
takes it. A comparison between parameters the owner never binds again and
literals is evaluated directly; any other condition goes to the guarded-arm
condition reader, at most 64 times for one call. A condition neither can
evaluate excludes nothing.

A raise before the changed line excludes a call only when that call is shown to
raise there, in one of two ways. Its arguments do not fit the signature. Or a
step the call reaches, an assignment, augmented assignment or expression whose
value is a binary operation between a parameter not yet bound again and a
number literal, does arithmetic the argument's type rejects: any arithmetic on
`None`, or on a string any operator other than `*` and `%` (`k += 1` with
`f(5, 'a')`). What a test expects to raise, a `raise` elsewhere in the owner and
a `try` in the test are not read, so a later `raise` of the same class does not
restore such a call.

With no other witness the finding is `weakly_exposed`, the reason names the
excluded call and why, and the boundary value is not offered as a repair target
when the path to the line already excludes it. A changed line under an `elif`
arm that every strong call is kept off, at least one by an earlier arm, reads as
an unreached arm (RIPR-SPEC-0260), only when every related test has such a call
and every other use of the owner read in the tests is a direct call with one.
An owner passed as a value, aliased, stored, partially applied, named by a
string, or called under an assertion that is not counted leaves the previous
verdict.
The finding names the way in when it is only plain comparisons between
parameters and literals. When such comparisons of one parameter with whole
numbers, `==` and `!=` included, leave no number, it says that no input runs the
line. When the way in is anything more, it names what kept the calls out and
offers no input and no repair card, because part of the way in would name inputs
that do not run the line.

Not covered, so the previous verdict stands: a `return` inside `for`, `while`,
`try`, `match` or `with` (the walk to a later raise stops there); nested
`if a: if b: return`; a raise from a called helper, an explicit `raise`,
division by zero or any other error type; decorated or recursive owners; the
compound-atom and uncredited-boolean readers, which do not ask this question;
and lines outside an `elif` chain for the unreached-arm reading.

For a plain two-return function whose only edit widens `a == b` to
`a <= b` or `a >= b`, equality takes the same path on both versions.
The distinguishing side is respectively `a < b` or `a > b`. A strong
direct pytest equality on that side witnesses the edit when exactly one
return matches the asserted scalar and the other direct assertions in that
test can pass on the same version. The reader supports bounded integers,
booleans, printable ASCII strings and simple f-strings over those values. A row
with an unreadable return or assertion cannot establish a witness (#18448).

In any other function, a comparison whose operator alone changes (`n <= 1` to
`n == 1`, `level == "minor"` to `level >= "minor"`) reads `weakly_exposed` when
every related call gives both comparisons the same answer (#20411). The missing
input is the side on which they differ, `n < 1` here. The comparison may be an
`if`, `elif` or `while` condition or a returned value, alone or as one term of
an `and`, `or` or `not`. Its operands are literals, module constants or
parameters that the function never binds again, so a call decides the answer
wherever the line runs. The rule only withholds credit. An input that tells the
operators apart, an argument it cannot read, a decorated or recursive function
and another caller of the function leave the finding to the other rules. A
change that differs at equality alone (`<` to `<=`) stays with the boundary
rule above. So does an edit that also changes the statement (`elif` to `if`), and
a comparison with a constant that another module may write (`demo.LIMIT = 2`).

The calls of the tests are taken for every call only when no file of the
workspace uses the function in a way the caller walk does not follow. Such a use
is the function as a value (`REG = {"f": f}`, `map(f, ns)`, `def run(n, fn=f)`), an
import under another name, a call at import time, in a class body or one of its
methods, in a decorated function, or in a nested function or `lambda`. In a test
file it is the function as a value (`parametrize("g", [f])`, `G = f`), a test
method that pytest does not collect in its own file, which a subclass elsewhere may
inherit, and a call in a file that holds no test (`tests/util.py`), whose helpers
the tests of other files call. In both it is the function fetched by its name as text
(`getattr(core, "f")`, `globals()["f"]`) or from `import_module(...)`; a name put
together from parts is not seen. An import counts only where it may give this
function: not one from a module that defines or takes another function of the same
name, nor one from outside the workspace. A test file that imports the function
under another name is read under that name too.

Static-limit findings must fail closed. They keep any observed reachability and
oracle facts, but their infection and propagation stages remain `unknown`, the
finding class is `static_unknown`, a typed stop reason is emitted, and no
canonical repair-gap ID or repair recommendation is emitted.

Direct weak findings may also carry activation-level missing discriminator
facts for the first preview repair classes. For example, a changed
`if amount >= threshold:` predicate can emit `amount == threshold`; a changed
`return 42` expression can emit `return value == 42`; a changed
`raise ValueError("positive required")` path can emit
`raises ValueError matching "positive required"`; a changed
`self.status = "paid"` assignment can emit `self.status == "paid"`; and a
changed `logger.warning("coupon expired")` call can emit
`log contains "coupon expired"`. A missing discriminator never restates the
changed production expression as its own oracle: an assertion such as
`result == sum(i.quantity for i in self.items) + 1` passes for every mutant of
that expression. The expected side of a returned value, returned-dict field,
constructor keyword, or plain assignment is kept only when it is one
independent literal (a single string, including one triple-quoted string,
number, `True`, `False`, or `None`; a string-delimited compound such as
`"Hello, " + name + "!"` is not one, and adjacent-string concatenation such
as `"a" "b"` is conservatively not one either).
Otherwise it is the `<expected value>` placeholder
(`return value == <expected value>`, `self.total == <expected value>`,
`result.total == <expected value>`), and no concrete expected value is
claimed. A signature line names no equality boundary (#17857): a `def` or
`async def` header, or a continuation line carrying the `->` return
annotation arrow, compares nothing, so a changed default such as
`fast: bool = True) -> None` yields no `True == None` discriminator and no
boundary repair card. These facts are evidence only until a later
repair-card contract supplies the test shape, verify command, receipt command,
and edit boundaries. Heuristic-only links, no related-test paths, and static
limits must not emit repair guidance. "Repair guidance" here means an
actionable repair target: a repair card, agent packet, placement, test node,
or verify/receipt command. It does not preclude generic non-repair-ready
advice: for a directly resolvable plain-function owner with no statically
linked test call, the adapter may name the owner and the honest ordered
route (add a relevant test/assertion, run the project's native verifier,
then refresh) while repair readiness stays suppressed (#10708). A decorated,
routed, command-registered, or otherwise indirected owner stays silent, and a
later transitive-reach limitation silences the advice again.

### Sink alignment visibility

The adapter already decides `exposed` vs `weakly_exposed` by whether a strong
oracle observes the changed sink (the revealability rule above). It must also
**surface** that decision so a consumer can see *why* a strong oracle did or did
not credit `exposed`, via four additive optional output fields. They are a pure
read-out: the boolean the classifier uses is derived from the surfaced
`oracle_alignment`, so the visible value can never disagree with the decision.

- `changed_sink` â€” the comma-joined significant tokens of the changed line.
- `observed_sink` â€” the strongest related oracle's assertion text.
- `oracle_alignment` â€” a controlled enum mapping to the existing branches:
  `direct` / `alias` / `changed_sink_token` appear only on `exposed` findings
  (strong oracle observes the owner name, an import alias, or a changed-sink
  token); `orthogonal` appears only on the fail-closed `weakly_exposed` branch
  (strong oracle observes a different sink); `unknown` covers every other
  finding (no strong oracle, or a `<module>` owner with no usable token).
- `alignment_reason` â€” a stable snake_case token explaining the value
  (e.g. `strong_oracle_observes_different_sink`).
  `strong_oracle_observes_owner_call_through_module` (`direct`) credits a free
  function whose strong oracle calls it through a module-identified spelling
  (`utils.sign(0) == 0`, `pkg.utils.sign(...)`, a function-local import) or
  asserts a local the same test bound once to such a call as its whole value
  (`result = utils.sign(0)`, not `result = utils.sign(0) or 1`; #4567). The
  call or local must be an asserted operand: nested in another call
  (`always_true(utils.sign(0))`) it is not the compared value. An exception
  assertion compares no operand, so for it the call is read in the code the
  assertion runs: its `with` body or its rule 13 callable
  (`with pytest.raises(ValueError, match="blank"): utils.sign(0)`; #14090),
  not when a `lambda` or nested `def`/`class` in that body defers it. A later import
  of the same name inside the test replaces the earlier binding, and the
  test's own `import pkg.mod as alias` is not a rebinding of `alias`. Those calls also bind boundary activation, so the
  relational-boundary gate still applies to them.
  `strong_oracle_observes_owner_protocol_entry` (`direct`) credits a dunder
  method owner whose strong oracle takes the builtin protocol entry on a
  receiver bound to its class as an asserted operand
  (`list(reversed(Range(0))) == []`), directly or under `list`/`tuple` only.
  `sorted`, `set` and `frozenset` erase the ordering the dunder determines and
  are not transparent here; any other wrapper may ignore the entry
  (`always_true(reversed(Range(0)))` stays `orthogonal`) (#8563).
  Unread owner-result field (#13827, the Python analogue of Rust #13804): a
  changed unconditional, top-level `self.<field> = ...` statement alone on
  the changed line (no other statement starts or ends there; the field not
  starting with `__`), whose right-hand side holds no call, walrus or bare
  `self`, in a plain method
  whose only `return` is its last statement `return self` (or in `__init__`,
  with no `return`) of a plain top-level class (no base, keyword, decorator, or
  class text naming `__getattr`, `__setattr`, `__delattr`, `__slots__`,
  `__dict__`, `__new__`, `__class__`, `property`, `getattr(`, `attrgetter`,
  `setattr(`, `vars(`, `locals(` or `globals(`; every method taking `self`
  first and running straight through, with no nested `def` or `class`,
  lambda, generator expression, `try`, `global`, `nonlocal` or import, since a
  closure kept from `__init__` can overwrite the field after the builder
  returns; nothing else in the owner module naming the class, since
  `Req.timeout = _fixed` after the class body replaces the method; an ASCII
  owner module and test body, since Python folds identifiers by NFKC; no dunder
  attribute in the class (`self.__getstate__()` returns the instance
  dictionary); no store
  to a method name on any base, since `self.timeout = ...` shadows the
  builder on the instance; a class body of only undecorated methods, literal
  bindings, docstrings and `pass`, since any other class-level value could be a
  descriptor; no `case` line; no class-level binding of the field; no other
  write of the field in the method; only plain assignments after the changed
  line besides the final `return self`, with no call and no bare `self`; no
  bare `self` anywhere in the class but the owner's final `return self` (an
  `s = self` or `self.me = self` alias can overwrite the field); no other store
  of `.<field>` in the class but `self.<field> = ...` in `__init__`, which runs
  first (another method's write, kept as a bound method, can overwrite it); no
  method name loaded in the class except as a call's callee (a bound method
  kept on the instance runs later); and no
  read of `.<field>` anywhere in the class, which could derive an attribute the
  test reads) stays `orthogonal`, but its `weakly_exposed` finding carries the
  evidence line `python_owner_result_field_unread: <binding>.<field> (<test>)`
  when the one related test is a strong, undecorated, fixture-free,
  module-level pytest function whose body is straight-line
  (`Assign`/`Expr`/`Assert`/`pass` only), binds `<binding> = Cls(...).method(...)`
  (or `Cls(...)` for `__init__`, `Cls` the test module's one import of the
  class, `from <owner module> import Cls` without an alias, which nothing in the test module
  rebinds or attribute-writes and no autouse fixture, setup hook or opaque
  module code can reach; the test module importing nothing else but `pytest`)
  exactly once, makes no call but the owner construction and call, names no
  dunder, uses
  `<binding>` only as reads of other non-dunder, non-method attributes (a
  bound method read like `reset = r.reset` can be called later; no call, method
  call, subscript, whole-value use, rebinding or walrus), calls the owner once,
  and never names the field anywhere in its text (nor `patch`, `mock`,
  `getattr`, `setattr`, `vars(`, `globals(`, `locals(`, `exec(` or `eval(`).
  The gap ledger delegates `orthogonal`/`strong_oracle_observes_different_sink`
  to an agent packet only with that line for the card's own selected test and
  `self.<field>` discriminator (reason
  `python_unread_owner_result_field_with_bounded_repair_route`); every other
  orthogonal card stays `python_oracle_alignment_pair_not_delegatable`. The
  card then suggests `assert <binding>.<field> == <expected value>`.
  `strong_oracle_observes_owner_result_field` (`direct`) credits the same shape
  with that repair applied: the field read once, only in one top-level
  `assert <binding>.<field> == <literal>` (either side, no message), so a
  repair the fact starts can close. A relational or computed comparison, or an
  owner that returns another object, takes no such credit.
  `strong_oracle_observes_constructor_call` (`direct`) credits a changed raise
  or guard in `__init__` of a plain top-level class with no bases, or in the
  `self`-only `__post_init__` of a plain `@dataclass` (neither class defines
  `__new__`; the dataclass defines no `__init__`), when the related row's own
  strong exception assertion builds that class inside its body through a name
  bound to the owner's module (#17856). The `__post_init__` must be a plain
  `def` with no `yield` or `yield from` (an `async def` or a generator returns
  unrun), and the decorator must be the standard library's `dataclass`, not a
  module-level function of that name, which may pass `init=False` (#19746).
  The class body names `__post_init__` nowhere else outside quoted text and
  other methods' bodies (a sibling that calls `self.__post_init__()` keeps the
  credit), and the `def` carries no decorator: a later rebinding (`__post_init__ = ...`),
  `del __post_init__`, a second `def` under an `if` or a decorator leaves the
  generated `__init__` calling something else (#20167).
  `strong_oracle_observes_removed_type_guard` (`direct`) credits an `__eq__`
  edit that deletes the leading `isinstance(other, <own class>) and` from the
  method's only `return`, when the remaining expression is exactly
  `self.<a> == other.<b>` (no call, boolean operator or conditional that could
  skip the read) and `<b>` is an attribute the class stores itself
  (`self.<b> = ..`) that no builtin literal has, the class defines neither
  `__ne__` nor `__getattr__` and, read from the parsed class, names no base and
  is plain (a builtin base answers `!=` itself), and a protocol-entry test with
  no `try`, `with` or `raises` that could catch the error asserts
  `Class(...) != <int, float, str, bool or None literal>` (or `not ... ==`).
  Calling the edited method with such a literal raises `AttributeError`, so the
  assertion fails after the edit. A literal on the left, a list or custom
  operand, an early exit before the `return` or an `==` read that expects a
  match keep the `dynamic_dispatch` abstention. The builtin-attribute list is
  a finite catalogue of the Python 3.14 literal types, not a general claim
  about Python semantics (#9619, #9421).
  `strong_oracle_observes_constructor_store` (`direct`) credits a changed
  `self.<attr> = <value>` of `__init__`, or a changed default on the one-line
  `def __init__` header that such a store reads, when a straight-line pytest
  test reads the attribute off the built instance (`lock = Lock()`, then
  `assert lock.<attr> is True`, or `Lock().<attr>` inline) and compares it
  with a literal by `==`, `!=`, `is` or `is not`. The credit computes the
  stored value before and after the edit and needs the comparison to hold for
  exactly one of them, so it reads only a stored literal, parameter or
  `not <parameter>` whose parameter the construction binds to a literal or
  leaves to a literal default (`None`, `bool`, `int`, `str`; identity only
  against `None`, `True`, `False`). The store is a one-line top-level
  statement, the only write of the attribute in `__init__`, with no `return`
  above it and no rebinding of the parameter either side of the edit reads;
  `__init__` uses its receiver
  only for plain instance attributes (no method call, property read or bare
  use); the class is plain, has no base, decorator, metaclass, attribute hook
  or class-level name for the attribute, and the module neither writes on the
  class, hands it to a call, nor loads its name for anything but a
  construction. The test file imports the class and at most `pytest`. Up to
  the assertion the test names the class only to construct it and touches
  the instance only through plain attribute reads, and every earlier
  assertion is a literal comparison that holds before the edit; a fixture, a parameter the call passes, an equal value (`1` ->
  `True` under `==`), an assertion both values satisfy, or any doubt keeps
  the prior reading (#17857).
  `strong_oracle_observes_changed_effect_channel` (`direct`) credits a
  changed write (`print`, a file write, a call on a passed collaborator, or
  a `self` field) whose strong oracle compares the channel that write
  reaches: captured output, the file read back, a mock call pinned with
  arguments, or the field read through a bound receiver (RIPR-SPEC-0238
  rule 17).

Effect-channel observations use native assertion and compared-operand spans.
The owner call must finish before the operand is read, including statements at
different columns on one line. Failure messages and weaker, discarded conjuncts
cannot supply a later read for an earlier comparison. Resolved assertion helpers
retain their call-site identity and require the owner to complete before their
arguments are evaluated.

These fields are advisory preview evidence; they do not change the
classification and do not claim runtime maturity. The contract does not bump the
JSON `schema_version`. Python's support tier remains governed by
[Support tiers](../status/SUPPORT_TIERS.md).

## Required Evidence

The Python preview contract is supported only when the implementation
can show:

- a fixture corpus pinning at least one example per owner kind above
- a fixture corpus pinning at least one example per oracle kind above
- a fixture corpus pinning at least one example per probe kind above
- a fixture corpus pinning at least one example per `static_limit_kind`
- fixtures cover plain `def`, `async def`, classes, methods, decorated
  methods, and module-level fixtures
- fixtures proving broad `pytest.raises` / `self.assertRaises` are recognised
  as weak error-path oracles while `pytest.raises(..., match=...)` /
  `self.assertRaisesRegex(...)` are recognised as exact exception observers
- classifier regressions proving a specific sibling exception class can
  distinguish a type-only raise edit, while a base class, wrong class,
  alias, foreign or rebound class, unreachable changed raise and message-only
  edit receive no finding-specific class credit; Unicode string lengths use
  code points, and unrelated assertions cannot replace the selected context
- a fixture proving unittest assertion argument shapes can identify field,
  output, and status-code oracles
- a fixture proving pytest and unittest related tests produce
  framework-shaped verify commands
- fixtures proving test-name and fixture-name proximity are related-test
  heuristics but remain explicitly uncertain
- a fixture proving a same-stem test that only calls a sibling owner is not
  related to an owner it never references
- fixtures proving Python preview findings carry stable canonical gap IDs
  across human, JSON, GitHub annotation, and SARIF output while static-limit
  findings remain limitation evidence rather than repair gaps
- fixtures proving non-static-limit Python findings carry RIPR infection and
  propagation evidence instead of placeholder unknowns
- fixtures proving static-limit Python findings fail closed as `static_unknown`
  with typed stop reasons and no repair recommendation or canonical repair-gap
  ID
- a fixture proving `functools.lru_cache` / `cache` / `cached_property` do not
  emit `decorator_indirection`, so a memoized owner with a direct exact test is
  credited and a twin whose test misses the change remains a gap, while `@retry`
  stays limited
- a decorator that hands the function back does not emit
  `decorator_indirection` (`returned_function.rs`, #21266). A module of the
  workspace defines it once, `def mark(f)` without a decorator of its own,
  and its body only sets attributes of `f` that do not start with `__`, puts
  `f` or its name in a `list`, `dict` or `set` of that module, and returns
  `f`. A forwarding wrapper is read the same way when it is imported or stands
  on a method. The owner's file binds the bare name once in any scope, one
  workspace module has the imported name, no other file writes to the
  decorator, and nothing else in the owner's file binds the owner's name (a
  later import, assignment, loop target or `global`). Any other form keeps
  the limit. Two of these forms keep it as well (#21932): an attribute the
  decorator sets is named in another workspace file, or in its own file beside
  `setattr`, `wraps`, `__init_subclass__`, `__getattribute__` or `__new__`, so
  other code may wrap the marked function; and a decorator that stores the function in a
  `list`, `dict` or `set`, unless a related test's selected assertion is
  strong, because `run("price", 3)` tests the function and names no call of it.
- a typing marker that a workspace module hands on is read like a decorator
  that hands the function back (`typing_marker_reexport.rs`, #21883):
  `from ._compat import override`, where every binding of `override` in
  `_compat`, in any scope, is an import of `final` or `override` from `typing`
  or `typing_extensions`, or an undecorated `def override(method): return
  method` (it may set `__override__` or `__final__` to `True` first), each at the top level or under an `if` or `try` there, and at least
  one is the import. A `global`, a walrus, a star import, a namespace write,
  a module `__getattr__` or the words `f_globals`, `f_locals`, `currentframe` or
  `_getframe`, or the module table in that module's code (the name or attribute
  `modules`, an import of it, the string `'modules'`), another file that writes to the name, or a top-level
  workspace module named `typing` or `typing_extensions` keeps the limit, and
  so do the owner-file conditions above
- a Django or Celery decorator that leaves a direct call as written is read
  like one that stores the function in a table (`library_decorators.rs`,
  #18099): the limit goes only when a related test calls the function and has
  a strong assertion for the change. Read are `@receiver(...)` from
  `django.dispatch`; `.connect` of a signal from `celery.signals`, or of an
  application's `on_after_configure`, `on_after_finalize` or `on_after_fork`,
  without `retry`; `@shared_task` from `celery`; and `@app.task` where `app`
  is bound once to `Celery(...)`, in the owner's file or in the one workspace
  module it is imported from. A task counts only with options that leave the
  call alone: `bind=True`, `base=`, `filter=`, `pydantic=`, `autoretry_for=`,
  and `**options` keep the limit. So does any sign that an application has a
  task class of its own, since `@shared_task` takes the class of whichever
  application is current: a workspace file that spells `task_cls`, or stores a
  `Task` or `__call__` attribute. A task runs its `run` attribute, so a file
  that names the function and stores a `run` attribute outside `monkeypatch`
  and `patch` keeps the limit as well, and so does a workspace module that
  stands in for `celery` or `django`. A file that stores `task` on an object
  spelled like the application (`shop.celery.app.task = ...`) keeps the limit
  of that application's tasks. Celery keeps one task for each name, so a task
  keeps the limit when its `name=` is no literal or stands on another task,
  or when another task is given the automatic name `<module>.<function>`.
  The library also runs these functions itself (a queued task, a signal), so
  a test that shows no direct call never makes them read `no_static_path`.
  A changed line that is one string item of a list or a call
  (`'user_count',` in `update_fields=[...]`) keeps the limit.
- a changed line of an `@overload` stub yields no finding
  (`overload_stub.rs`, #21265), like a line under `if TYPE_CHECKING:`
  (#14156). `overload` is imported once from `typing` or
  `typing_extensions`, the stub's body is a docstring, `...` or `pass`, its
  defaults are constants, and the next definitions of the same name follow
  directly. A test that reads the stubs through `typing.get_overloads` could
  see the edit; the reading does not look for one.
- a corpus row (`py-shapes-decorator-wrapped-return`) and unit tests proving a
  workspace-local forwarding decorator does not emit `decorator_indirection`
  (#9619). Accepted: a bare `@name` over a module-level `def name(fn)` bound
  once in the owner's file whose wrapper takes only `*args`/`**kwargs`, may run
  side-effect calls that neither touch the arguments nor call or reset `fn`
  (plain `fn.__name__`-style reads are allowed), is optionally decorated by
  plain `functools.wraps(fn)`, and ends with `return fn(*args[, **kwargs])`.
  Rejected, keeping the limit: called or grouped decorator spellings,
  transforming, swallowing or retrying wrappers, `yield`/`await`, a wrapper
  name or parameter that shadows `fn`, rebound decorators, and
  repo-mode classification (no owner source). An imported or method-scoped
  one needs the workspace reading above (#21266)
- fixtures proving the first repair classes carry activation-level missing
  discriminators for predicate boundaries, return values, exception paths,
  field/object values, and output/log/call effects
- fixtures proving strong-oracle, no-path, heuristic-only, and static-limit
  cases suppress repair guidance rather than becoming repair-ready work
- a check-output gap-ledger fixture proving Python repair cards can become
  bounded agent packets with verify and receipt commands while remaining
  preview/advisory
- outcome fixtures proving Python canonical gaps can close, remain unchanged,
  reopen, strengthen without closing, and weaken across check-output snapshots
  while preserving static/advisory receipt language
- a field/object fixture proving a returned constructor keyword such as
  `return User(active=True)` can route to a syntax-only object-field repair
  card with a discriminator such as `result.active == True`, a direct
  object-field assertion shape, and a stop condition when the returned object
  does not expose that keyword as a public field or attribute
- a non-boundary return-value outcome fixture proving a weak broad assertion can
  become an exact return assertion and close the canonical Python gap
- a non-boundary exception-path outcome fixture proving a weak broad exception
  observer can become exact message evidence and close the canonical Python gap
- a non-boundary field/object outcome fixture proving a broad object truthiness
  assertion can become an exact field assertion and close the canonical Python
  gap
- a non-boundary output/log outcome fixture proving a broad output observer can
  become exact output text evidence and close the canonical Python gap, while
  containment checks such as `"..." in caplog.text` remain conservative weak
  evidence
- fixtures proving direct weak related pytest and unittest tests are preferred
  as `strengthen_existing_test` repair targets instead of redundant new tests
- output tests proving eligible Python repair cards are projected into GitHub
  annotations and diff-scoped SARIF as advisory repair context, and proving
  no-action/static-limit Python findings project explicit no-repair-card and
  no-agent-packet annotation context, not gate or receipt authority
- a fixture proving `mock.assert_called*` is recognised as a
  side-effect oracle
- a fixture covering parametrized `pytest` cases
- a fixture covering pytest fixture parameters and a non-exact
  output/log oracle shape
- generated CI fixtures cover Python preview output visible only when
  `[languages]` declares `python`
- LSP protocol smoke covers a Python seam diagnostic, hover, code
  action, and evidence packet
- VS Code e2e smoke covers opening a Python file when the adapter is
  enabled
- `cargo xtask dogfood` records a checked Python preview receipt
- the capability matrix gains `Python preview static facts` at `alpha`,
  marked preview, with metrics from RIPR-SPEC-0026 plus Python-specific
  counts where the language adds vocabulary

## Non-Goals

- No type checking (`mypy`, `pyright`, `pytype`).
- No `pyproject.toml`, `setup.py`, or `requirements.txt` parsing.
- No virtualenv resolution or installed-package introspection.
- No runtime test runner integration beyond syntax pattern recognition.
- No `@dataclass` semantic expansion beyond detecting the syntactic
  shape.
- No mocking framework introspection beyond syntactic recognition.
- No automatic source edits, generated tests, or provider calls.
- No claims of parity with Rust evidence.

## Acceptance Examples

1. Function with boundary gap:

   ```python
   def apply_discount(amount: float, threshold: float) -> float:
       if amount >= threshold:
           return amount * 0.9
       return amount
   ```

   Existing tests:

   ```python
   def test_discount_applies_above_threshold():
       assert apply_discount(100, 50) == 90

   def test_no_discount_below_threshold():
       assert apply_discount(10, 50) == 10
   ```

   Expected static evidence:

   - owner: `apply_discount` (`function`)
   - predicate probe: `amount >= threshold`
   - oracle: `exact-value` via `assert ... == 90` and `assert ... == 10`
   - missing discriminator: `amount == threshold`
   - finding emits `language = "python"`,
     `language_status = "preview"`, `owner_kind = "function"`

2. Error path with `pytest.raises`:

   ```python
   def test_rejects_negative_amount():
       with pytest.raises(ValueError):
           apply_discount(-1, 50)
   ```

   Expected static evidence:

   - oracle: `error-path`
   - the `pytest.raises` context manager is recorded as the discriminator
     surface

3. Decorator indirection limit:

   ```python
   @retry(times=3)
   def fetch_total(client):
       return client.get_total()
   ```

   Expected static evidence:

   - probe emits `static_limit_kind = "decorator_indirection"`; finding
     stays conservative.

4. Functools memoization is not decorator indirection:

   ```python
   from functools import lru_cache

   @lru_cache
   def format_year(year):
       return "%03d" % (year % 100)

   @lru_cache(maxsize=None)
   def century_index(year):
       return year % 1000
   ```

   Expected static evidence:

   - neither owner emits `decorator_indirection`;
   - a direct exact-value test on `format_year` can credit the owner;
   - a related test that reaches `century_index` without observing the
     changed return remains a gap.

5. Typing markers are not decorator indirection:

   ```python
   from typing import final, override

   class Child(Base):
       @override
       def rate(self, n):
           return n + 1
   ```

   Expected static evidence:

   - `@final`, `@override` and `@no_type_check` written as plain names (and
     `typing.` / `typing_extensions.` qualified or aliased spellings; the
     `typing_extensions` spelling covers `final` and `override` only) return the
     function unchanged, so the owner emits no `decorator_indirection`;
   - a rebound receiver, a competing alias, a local same-named decorator, a
     marker written as a call (`@final(wrapper)`), a file where the marker name
     appears anywhere other than a `@name` decorator line or a `typing` /
     `typing_extensions` import (a `def`, `class`, assignment, tuple or loop
     target, nested or class-scope rebind, `try`/`except` import fallback), a
     star import from another module, or any decorator in the file that is not
     a plain dotted name (`@registry["x"]`, `@(lambda f: g)`) stays
     `decorator_indirection`. This is a lexical fail-closed screen, not a scope
     analysis, so an unrelated mention of the name (a docstring, a parameter, a `typing.` annotation for the qualified spelling) or a trailing comment on a decorator line also keeps the limit, and a rebind with no literal identifier (`globals().update(...)`, `exec`, a Unicode-normalised spelling) is not seen; a decorator line must be a dotted name or one call closing at the end of the line, so a subscripted, conditional, lambda, triple-quoted or multi-line call decorator withholds trust for the whole file (parentheses inside single-line string literals are skipped), as does a lone carriage-return line break (the lexical screen assumes the parser's pre-3.12 string lexing); `typing.overload`, `abc.abstractmethod`,
     `contextlib.contextmanager` and `property` also stay limited.

6. Simple route decorator repair:

   ```python
   @api.post("/checkout")
   def checkout(coupon_expired):
       response.status_code = 422
   ```

   Expected static evidence:

   - route decorator is preserved as owner context rather than treated as
     arbitrary decorator indirection;
   - probe can emit a field/object repair card with missing discriminator
     `response.status_code == 422`;
   - finding remains `preview` / advisory and does not execute route
     registration.

## Test Mapping

Wrapped statement checks in `crates/ripr/tests/python_wrapped_statement.rs`
cover whole and partial changes, adjacent statements, mixed readings and
the rendered range. `wrapped_statement::tests::different_evidence_blocks_an_equal_verdict`
checks equal-class evidence and scope changes.

Finding-specific exception-variant credit (#12952) is covered by the eight
`specific_exception_variant_*` tests in
`crates/ripr/src/analysis/language/python/exception_variant_tests.rs`.
They exercise the public classifier through real owner/test extraction,
including exact selected-context alignment, passing literal prefixes and
blocked paths, import and class identity, builtin shadowing, Unicode length
boundaries, explicit module/framework admission and the sole type-only edit
requirement.
The full `check_workspace_with_config` path is covered by
`crates/ripr/src/app/tests/python_exception_variant.rs::check_output_python_exception_variant_preserves_import_environment_guards`:
flat-layout imports retain credit with cold and warm file facts, Unicode
inputs preserve the changed-raise boundary, and configuring an unrelated
`src` import root refuses credit until the own-directory configuration is
restored.
The same module's
`check_output_python_exception_variant_rejects_framework_shadows` checks
source module/package and compiled-shadow presence at root, test and owner
directories. Each shadow removes the credit without changing the canonical
gap, and removing it restores credit through the real workspace pipeline.
`check_output_python_exception_variant_admits_scanned_src_imports` covers
the canonical src layout with cold and warm facts, configuration refusals,
framework shadows under `src`, active initializers and mixed class/function
module spellings. `check_output_python_import_identity_checks_excluded_module_sources`
checks direct `core` and full `src.core` imports against excluded source
shadows, with gap identity and removal/restoration controls.
`check_output_python_import_identity_rejects_non_module_paths` refuses
dotted file/directory components and a workspace `sys` shadow.
The fixture `python_exception_framework_shadow_no_credit` and its
RIPR-SPEC-0108 corpus fragment independently forbid promoting a local
`pytest.py` context that suppresses both exception classes.
`python_exception_dotted_module_no_credit` independently forbids treating
the physical filename `fx.core.py` as the imported package module `fx.core`.

Default-prefix regression cases live in
`crates/ripr/src/analysis/language/python/owners_tests/tests.rs`. They exercise
module functions, pytest methods, unittest methods, and async definitions;
exclude near-miss names and helpers; and check that collected tests retain
framework-specific selectors and relate only to the referenced owner.

Functools memoization transparency (`lru_cache` / `cache` /
`cached_property`) is covered by
`crates/ripr/src/analysis/language/python/static_limits.rs` tests and
`fixtures/python_functools_memoization_not_indirection`. Typing-marker
transparency (`final` / `override` / `no_type_check`) is covered by the
`typing_marker_*` tests in the same file. Arbitrary
decorators such as `@retry` remain limited via
`fixtures/python_decorator_indirection_limit`.

Follow-up fixtures and tests cover the owner, test, assertion, related
test, probe, and static-limit cases listed under Required Evidence, plus
generated CI behavior and LSP smoke coverage. The CLI first-use path also
checks that `ripr pilot` can surface a top Python repair card from diff-scoped
preview evidence without requiring a Cargo workspace, that pilot's next
commands then follow that card's route instead of the diff-first
`ripr check` route (`ripr first-pr` before the edit to name the receipt
command, unless the card carries one; then the test edit, the card's verify
command, and the receipt command), and that `ripr first-pr`
can route an existing Python preview GapRecord into a preview-limited
start-here packet for a Python project root. A Python project root is one with
Python markers or source at the root, or one whose resolved `ripr.toml` (its
own or one inherited from an ancestor, as `ripr check` resolves it) explicitly
enables Python while Python source sits below it (a nested `py/pyproject.toml`
layout `ripr check` already analyzes, #15573); first-pr's root admission,
project preflight row and check-output ledger route share that one decision.
No config, a config enabling only another language, or a tooling-only
`pyproject.toml` with no Python source does not admit the root, and the
`wrong_root` reason names any Python packages found below it. The first-PR mapping also covers
the direct `--check-output <check.json>` bridge that materializes the
check-output-derived gap decision ledger before selecting the same preview
Python repair card. When that start-here packet ends with a
`ripr receipt write` receipt, which records only the verify status it is
given, and the ledger names its check-output input report, the packet also
carries `selected.static_recheck_command`: a `ripr check --worktree` run from
the same merge base compared with that input report by `ripr outcome`. The
comparison is static movement, not runtime or mutation evidence, and it is
omitted when the ledger's input report is unnamed or absent. The repo-ops PR summary also projects the top eligible
Python preview repair card from `actionable-gaps.json` so local reviewer
packets preserve the same canonical gap, missing discriminator, verify command,
receipt command, and advisory boundary. Editor projection accepts bounded
`python -m pytest ...` (and the bare `pytest ...` form earlier artifacts
carry) and `python -m unittest ...` verify commands from Python
GapRecords, can copy a bounded Python agent packet from current actionable
GapRecords, can copy a full repair card with a current validated GapRecord
freshness cue, can copy a fail-fast pytest skeleton, and can open the
suggested test file when the repair route carries a bare test name.

The single-literal expected-value rule (including one triple-quoted string,
and excluding compounds and adjacent-string concatenation) is covered by
`crates/ripr/src/analysis/language/python/tests.rs::classify_change_never_restates_changed_expression_as_discriminator`.

The pre-parse nesting budget (`parse_budget.rs`, #4109) counts brackets inside
an open string literal so a deeply bracketed literal still declines, but a
closed literal cannot leave a bracket open for the code after it. Unbalanced
brackets in separate literals such as `"\x1b[31m"` therefore do not accumulate
into file nesting (#8561): covered by
`crates/ripr/src/analysis/language/python/parse_budget/tests.rs::unbalanced_brackets_in_separate_strings_do_not_accumulate`
(including real nesting after the table still declining) and the CLI test
`crates/ripr/tests/python_parse_nesting.rs::unbalanced_bracket_string_literals_do_not_trip_the_nesting_budget`.

The pre-parse decimal-integer budget (`decimal_integer_budget.rs`, #20754)
declines plain decimal integer literals longer than CPython's default
4,300-digit `int_max_str_digits` limit before `rustpython_parser` builds a
`num-bigint` value (quadratic decimal parsing). Digit separators count as
digits; f-string replacement fields are scanned as code; strings, comments,
floats (including a trailing `.` or `.e` exponent without a fraction),
imaginary `j`/`J` suffixes, and radix literals are not mistaken for decimal
integers. Foreign-index lexes and other substrate consumers honor the same
refusal before RustPython's lexer runs: every reader of the adapter reaches the
lexer and the parser through `rustpython_substrate.rs`, which answers such a
source with a lexical error, and the CLI test
`crates/ripr/tests/python_read_budget.rs::a_very_long_number_in_the_changed_file_is_a_named_limitation`
runs the check on a literal of a million digits. Covered by
`crates/ripr/src/analysis/language/python/decimal_integer_budget/tests.rs`
and `module_parse_tests.rs::an_oversized_decimal_integer_refusal_never_reaches_the_parser`.

Package re-export reach is covered end to end, in diff and repo mode, by
`crates/ripr/src/analysis/language/python/reexport_tests.rs`: attribute calls
through an explicit `__init__.py` re-export, `from package import name`
module identity, a star re-export honoring `__all__`, and the negative
controls (a name `__all__` omits, a name quoted elsewhere but not in
`__all__`, a sibling name, a renamed re-export, a shadowed package alias, an
initializer that binds the name twice, an initializer that reassigns, deletes
or conditionally rebinds it, and an `__all__` replaced by an import), a
binding of another name that keeps the re-export, and a docstring that
mentions `__all__` without binding it.

The curated upstream Werkzeug #2065 case lives under
`fixtures/python-real-repo-evals/werkzeug-multiple-cookie/` and is referenced by
the existing Python eval corpus. Its native broken/fixed and assertion-removal
controls establish the `getlist("a") == ["b", "c"]` answer key independently
of analyzer output. Fixture-contract checks bind retained bytes and execution
records; the documented pytest replay executes the native controls separately.
The recorded historical `cached_property` limitation is not a permanent
expected capability boundary. Future promotion requires resolved descriptor
reach, effective-versus-weakened observer separation, and conservative
unknown/rebound-decorator controls before actionable guidance.

## Implementation Mapping

Follow-up implementation belongs to Campaign 27 work item
`analysis/python-preview-adapter`. The boundary, router, repo config,
and additive output metadata land first under RIPR-SPEC-0026 work items.
This spec PR records the per-language contract; no analyzer behavior
changes in the spec PR.

## Later Amendment

RIPR-SPEC-0238 (2026-10-04) owns the Python assertion table, per-test
oracle selection, the error-path gate, relation order and static-limit
precedence. It corrects three oracle lines in place above: `!=`,
`isinstance` and `assertNotEqual` were listed as broad, broad-type and
exact-value oracles, but the code records all three as
`relational_check` / weak, and no broad-type kind exists.

## Helper Inlining Amendment (2026-10-22, #9636; widened 2026-12-27, #21506)

A test that calls an assertion helper of its own file, such as `check_pass(50,
True)` over `def check_pass(score, want): assert passes(score) == want`, reads
as the helper's statements with each parameter replaced by its argument,
`;`-joined where the call stood; every other line keeps its number. The rewrite
is credit or unknown only: the substituted asserts pass through the ordinary
oracle admission, so a weak or unrecognised assert is no stronger than when
written inline; no new finding kind or repair rule is added and the ordinary
classifier applies. It applies only to test files, and only where both spellings
run the same code. All of these must hold; otherwise the call reads as before:

- the helper is an undecorated, synchronous `def` of the module, or a method of
  the test's class called on the test's own `self`, with no `*args` or
  `**kwargs` and only literal defaults. Its class is the only one of its name
  and has no decorator but `pytest.mark`, and neither it nor a base of this file
  spells `__dict__`, `__getattribute__` or `vars(` or takes a keyword such as
  `metaclass=`, nor is a base a name the module assigns or a call of its
  function; a base class in another file that replaces its methods is not seen.
  A test that a class of another file inherits keeps its `self.` calls, since
  that class may define the method again. The file defines the name once, and
  mentions it otherwise only in direct calls, comments and docstrings;
- the helper's body, after an optional docstring, only binds plain names, each
  once and none a parameter, asserts, or calls something as a statement, with at
  least one assertion or call of another helper. It holds no `lambda`,
  comprehension, f-string, walrus, `await` or `yield`; an assert message that is
  not a plain name or literal is left out. A name bound to one plain call is
  replaced by that call (`assert total(0) == False`) when the next statement
  alone reads it, once and first, and asserts on it as it is: whole, after
  `not`, in one comparison or as an argument of an assertion. A computed value
  or assert, such as `total(size) // 10` or `str(out)[0]`, keeps the binding: it
  can hide a change of the result. Another name stays its own statement, for one
  call per test, only when neither the test spells that name nor a helper of the
  file reads it from the module;
- the file does not use `globals(`, `exec(`, `eval(`, a star import or
  `__getattr__`, or a `setattr` whose target name is not a string;
- every call of the helper in the file is read, here or through another helper.
  If one stays, the inputs it may pass are unknown, so only the simplest shape
  is read: a function of asserts alone, none with `{` or `[`, that a
  module-level test of calls and asserts gives positional literals;
- neither the helper nor an argument spells a name that the module imports and
  then binds again at its top level, such as `fee = Mock()`, except in that
  simplest shape;
- the call is a whole statement of a `test*` function or method, nested blocks
  included, but not one in a `raises` block. A call of several lines is alone on
  them but for a comment. Several statements are not written after `if ready:`
  or on the first line of a longer statement. The test holds no `match` and
  binds no name that the helper reads from the module;
- each argument stands where it means the same. A literal can stand anywhere.
  Any other argument can raise, so the helper must read its parameter, and not
  only in an assert message: a plain name (that no function declares `global` or
  `nonlocal`) or a capitalized attribute of an imported or module-level class or
  module (`Color.RED`), taken not to change, any number of times; a list, tuple,
  dict, set or new object of such a capitalized class once; any other call or
  attribute, or a dict with `**`, at most one per call, once and before the
  helper runs anything. The result of a call must also be asserted on as it is.
  Inside a `with` or `try` block, or under a decorator other than a plain
  `pytest.mark`, which may handle the error, that last rule also holds for every
  call and attribute, a dict key or set element that is not a literal, and a
  name bound neither in the module nor earlier in the test, by an assignment,
  loop or `with` of the call's own block or one around it. A name that the test
  deletes, or binds with `except ... as`, does not count. A name that the test
  binds only later is not bound there, although the module binds it too, and a
  `with` of several items binds its names in its own block.

The names that a helper's kept bindings leave in the test are read with the rest
of its bindings: `first = f(n)` and `assert f(n) == first` compare the function
with itself, and stay a weak check.

A helper that calls nothing but builtins and assertions, such as `assert
obj.writes == want`, takes literal arguments only: `helper_assertions` (#9419,
#9711) reads its other calls and also asks whether the object still holds what
the test ran. A helper that calls another is read through up to three calls, and
a call whose statements would make its line longer than 4,000 bytes stays. A
rewrite that does not parse is discarded and the original source is read.

Statements that `;` joins on one line, by this rewrite or by hand, are read one
by one when the boundary and removed-term rules look for what observes a call: a
strong assertion beside a bare `total(0)` or `assertIsNotNone(total(0))`
observes its own call only.

The arithmetic rule needs every input the tests pass, and stands down when code
outside the test functions names the changed function (#16973). A helper whose
every call was replaced is not such code: its calls are read in the tests
(#22204). Neither is a function that nothing can run: one `def` or `async def`
at module level with no decorator, a name that pytest and unittest do not run
by themselves (not `test...`, `setup...`, `teardown...`, `pytest_...`,
`load_tests` or a name that starts with two underscores), and no other spelling
anywhere in the file, comments and strings included, except in the body of
another such function: functions that only call each other, or one that calls
itself, run no more than one nothing names. A default or a decorator is not
part of a body, since it runs at import, and neither is a doctest example
(a name after `>>>` on its line, on a `...` line, or on the line after a
backslash that ends such a line), which `--doctest-modules` runs. A file that reads its
own names at run time (`globals`, `exec`, `eval`, `locals`, `vars` and
`dir` as a word of their own, called or not, so `os.mkdir()` and `tmp_dir` are not `dir()`
while `look = vars` is a lookup;
`sys.modules`, `inspect`, `__import__`, `import_module`, `__dict__`,
`f_globals`, `__globals__`, `run_path`, `run_module`, a `.module` attribute, a
star import, a module `__getattr__`, a `setattr` whose target is not read) has
no such function. Its body is read again when a pytest setting in a folder
above the file names `python_functions` or cannot be evaluated, since the
function may be a test there, and when something outside the file may run it:
another Python file of the run spells the test file's name, in an import, a
string or anywhere else; the test file's name is not one word, which no such
search finds; any file of the run reaches test modules without naming them
(`.module`, `session.items`, `run_path`, `run_module`, `__globals__`); or a
file of the run was refused or could not be read. A caller in a file the run
never lists (a doctest text file, a folder the walk skips, an installed
plugin) is not seen. A method that nothing
calls is still such code. A helper is still such code when a call of its
simplest shape was read beside one that stayed, or when another test file may
call it: an import statement of that file, at any depth, names this file or a
folder of its path that has `test` in its name. A helper handed on another way,
by a support module elsewhere, a `conftest.py` of a sibling folder or a module
imported by a string, is not seen, and neither is a test file in which RIPR
reads no test of its own (its only test stands under `if`, is made by a call, or
is inherited). An input passed there is missed, so the change reads
`weakly_exposed`: chosen over an `exposed` for every helper whose inputs cannot
tell the versions apart.

A helper in another file (#9419), a helper with control flow, and a helper that
returns a value (related through #15350) are not inlined.

## Predicate Swap Amendment (2026-10-30, #9186)

A changed predicate that swaps one single-operand test of an owner parameter
for another (`x is None` to `not x`) is `weakly_exposed`, not `exposed`, when
every strong related call binds that parameter to a literal on which both
tests agree. The rule is a closed allow-list that keeps the existing verdict
on anything unrecognized: the parameter may be mentioned in the owner body
only in plain read statements (the changed line included), and a related test
body may make only recognized calls (the owner, the `assert` statement, named
`self.assert*` methods, known builtins and `pytest` helpers) with no
non-ASCII identifier letters, f-strings in the owner, subscript or call-result
callees, f-strings, or non-call mentions of the owner. A function owner is
recognized only under its imported name or a module alias the reader
resolves, never through a receiver alias (`m = src.lib; m.pick(0, 3)`,
`self.lib.pick(0, 3)`); an owner docstring holding `>>>` refuses. The test
file source is not read, so these shapes are known limits: an owner call at
module level (`R = pick(0, 3)`), in a class attribute, in `setUp`, in a
decorator (`@pytest.mark.parametrize('v', [pick(0, 3)])`), or in a conftest
or autouse fixture, a module-docstring, README or `.txt` doctest, a
`--doctest-modules` run over test or source files, a helper or runner table defined at module level
and seen only through its call in the test body, a discriminating call under
a non-strong oracle (`assert not pick(0, 3)`), and an owner doctest the
reader does not see. The change is only `exposed` to `weakly_exposed`, the
conservative direction.

### A condition that becomes a comparison (#23015)

A call on the new bound is no witness when the old condition was no comparison
and took the same branch for it: `not total` to `total <= 0`, tested with `0`,
differs only for a negative number. When every strong related call can be read
and gives the old and the new condition the same truth value, the finding is
`weakly_exposed`. It names the missing input only where no test reaches the
function through other code. A call the edit turns, or one that cannot be read,
keeps the existing verdict.

### Compound and `self.<attr>` operands (#11890)

The same closed allow-list also reads a compound `and`/`or` condition when the
joining operators match and exactly one operand differs between the old and the
new condition, both differing operands being single-operand tests of the same
name (`self.port and self.port != 80` to `self.port is not None and
self.port != 80`). The tested name may be `self.<attr>` instead of a bare
parameter when the owner's class `__init__` assigns `self.<attr> = <param>`
exactly once, nothing else in the class writes `self.<attr>`, and every strong
related call builds the receiver inline (`Addr("h", 8080).authority()`) with a
scalar literal for that constructor parameter, an omitted default included.
Anything else keeps the existing verdict: two differing operands, an unknown
constructor keyword, a missing required constructor argument, a receiver built
elsewhere, a later write to the attribute, a falsy constructor argument that
separates the two tests (`Addr("h", 0)`), and every other shape the #9186 rule
already refused.

The class-wide check also refuses the mapping when a `setattr` or `delattr`
call, including its dunder form, could replace or remove the attribute. It
checks stores and mutations through `__dict__` and `vars(obj)`, including
unknown keys and direct aliases of those dictionaries. Calls to
`operator.setitem`, `operator.delitem` and `operator.ior`, including their
dunder forms, use the same key checks when the first argument is the
instance dictionary. A lookup or a write to a different literal key leaves
the mapping intact. Arbitrary call aliases and writes outside the class
remain outside this check.

## Deleted Guarded Line Amendment (2026-10-31, #11889)

A deleted behavior line (a removed-only record, RIPR-SPEC-0156) inside a
guarding `if`/`elif`/`else`/`while` arm is `weakly_exposed`, not `exposed`,
when every strong related call provably fails the guard that enclosed the line
in the old file: the line ran under no observed input, so no strong oracle can
notice its removal. The guarded-arm reader is the one used for live lines
(#7392); it is handed the old file text, the owner re-spanned there and the
old line number. A removed block header is read at its first removed body line
so its own condition is among the guards walked. The rule is a closed
allow-list that keeps the existing verdict on anything unrecognized: the owner
must be a single-line `def` whose header reads the same in the old and the new
file, the nearest enclosing scope above the line in the old file must be that
header, and the guard conditions must be comparisons over call arguments
(`and` conjunctions only; `or`, `not`, bare names, `is None` operands, computed
operands, rebound parameters and calls no row binds all fail open). A removed block whose body is only partly deleted (a kept line dedented out of the guard), and any diff that adds or removes a module-level assignment, also fail open.

A conjunction is false when any conjunct is false, so a conjunct this reader
cannot evaluate no longer hides a false one (`vip and total > 1000`); this
also applies to live guarded lines and only moves a verdict from `exposed` to
`weakly_exposed`.

A deleted guard that also names a local or a module constant is read through
its parameter-only `and` conjuncts (#11889 residual): in
`if seq_index is None and start < 0:` the conjunct `start < 0` is evaluated
and `seq_index is None` is dropped, so a row with `start = 0` is excluded
whatever the local held. Names other than owner parameters resolve on the new
side and stay untrusted, so a guard over them alone, or one whose parameter
conjuncts all hold or cannot be read, keeps the existing verdict. A guard
holding `or`, a conditional expression, a `lambda` or a comprehension is read
whole (parameters only) or not at all: dropping an operand there can turn a
true guard false. A conjunct that calls or binds something
(`fill(items) and len(items) > 0`, `(n := seen) and start < 0`) can change
what another conjunct reads, so such a guard is not read at all, on either
side; the `isinstance(` and `len(` atoms the guard reader evaluates itself are
not such a call. A call is a `(` outside string literals that follows a name,
`)` or `]`; a parenthesis after a keyword opens a group or a display
(`kind in ('a', 'b')`, `not (x)`) and is not one. An early exit or an `if`/`elif` chain condition keeps a row
off the line by holding, which a partial conjunction cannot show, so those are
read only when the whole condition names parameters alone. The reported guard
text stays the whole condition.

## Cross-Module Caller Amendment (2026-11-08, #12955)

A top-level helper that no test calls itself, reached by a test only through a
function of another module that imports it, no longer reads `no_static_path`.
The first `helper_owner_call` hop may also enter from a top-level function of
another module that binds the helper through `from <helper module> import
<name>` (aliased or not) and bare-calls that binding; later hops stay in the
file of the function they call, within the same hop and caller bounds, and past the
module boundary only top-level functions are callers. A method of another
module is followed under its own rule below (#23362), because a test's bare
call of its name is not shown to reach it. Such a
test is related with the reach-only `cross_module_caller_call` relation: it
carries no graded oracle, and when every related test is reached that way the finding
is `static_unknown` with no repair card. Its limit is `missing_import_graph`,
naming the caller and its file, unless a limit read from the changed line itself
(for example `dynamic_dispatch`) applies first; either way the finding stays
`static_unknown`. A test that also reaches the helper through a
same-module caller keeps the existing `helper_owner_call` reading.

The binding is read from the caller file's top-level import statements and
top-level definitions only: the import's module must be the helper's module
under the same provenance rules a test import uses (src-layout ambiguity and
rival definitions included); it must be the only top-level import binding that
local name; and no top-level `def` or `class` of the caller's file may share
it. A module-level assignment, or a second import inside a `try`/`if` block,
that rebinds a name a top-level import already binds is not seen, so that
top-level binding can still make an edge; that only moves `no_static_path` to
`static_unknown`. A binding that exists only inside a module-level `try`/`if`
block makes no edge; one inside the calling function's own body is read as
below (#19926). A star import, a parameter or
local rebinding, a binding passed as a value rather than called, and a
same-named function of another module make no edge. When more than 32
top-level functions of other modules call the helper, none of them is followed; with no
other related test the finding is `static_unknown` and says that reach through
them was not checked, so a heavily imported helper never reads
`no_static_path` on that account alone.

A module-qualified call is an edge too (#17854). When the caller's file binds
the helper's module to one local name (`from pkg import matrix`, `import
matrix`, `import pkg.matrix as m`) and the function calls `local.helper(`,
the first hop enters as above and the finding reads the same
`static_unknown`. The import's whole dotted module must be one of the
helper's module paths under the same provenance rules; a package re-export is
not followed. The receiver must be one bare name that is not a parameter of
the caller, that the caller's body does not bind, that no other top-level
import, `def` or `class` of the file binds, and that no module-level
statement may rebind; a longer dotted receiver (`pkg.matrix.helper(`) makes
no edge. The calls are a persisted per-file fact.
Pinned by `python_module_qualified_helper_caller` and
`python_module_qualified_helper_param_receiver`.

An import in the calling function's own body is an edge too (#19926). When a
top-level function of another module binds the helper with `from <helper
module> import <name>` (aliased or not) in its own scope, including inside an
`if`, `try`, `with`, `match` or loop block of that scope, and calls that local bare in
its own scope or in a scope nested in it (`cached` importing `_wrapper` and
calling it from its inner `decorator`), the first hop enters as for a
module-level import and the finding reads the same `static_unknown`. The
import's module must be the helper's module under the same provenance rules.
The local must be bound exactly once in that scope, by that import; it must
not be a parameter of the function (`*args` and `**kwargs` included), be
declared `global`, or be bound in any nested scope (a parameter or type
parameter of a nested `def`, `class` or `lambda`, a nested function or class
local, a `nonlocal`, a comprehension target). An import inside a nested scope only, a
call in the function's own decorators or parameter defaults, and a routed
handler make no edge. Module-level bindings of the same name do
not matter, because the local shadows them. Pinned by
`python_helper_imported_in_caller_body`.

A class method is a caller too, with the proof on the test (#23362). A method
leads to the helper when it calls it from another module through one of the
bindings above, calls a followed function of its own file, or reaches such a
method, or a method of the helper's own file that calls it, through `self.`. A
test is related through it only when it calls the method on a receiver bound to
the method's class (`Store().prune(`, a local or a setup or fixture instance
built from the imported class) and replaces neither method; a bare `prune(`, a
`.prune(` on another object, or an import of the class alone relates nothing. A
test that another caller already relates keeps it. The relation is the same
reach-only one, so the finding reads `static_unknown` and never credits the
test. More than 32 methods of other modules are not followed and are named as
above. Pinned by `tests/python_method_entries.rs`.

## Bracketed String Argument Amendment (2026-11-16, #13875)

A line holding only a string literal is a docstring or standalone string
statement, and is a no-op, only when it does not start inside an open `(`,
`[` or `{`. Inside brackets it is an argument, often one part of an implicitly
concatenated message, so changing it changes a value. Bracket-continuation
lines come from one lex of each side: the new file and the rebuilt old file.
Such a line, including a `"msg",` form with an argument comma or a trailing
`# comment`, takes the probe
family of its whole enclosing statement, which also selects the related
assertions it is judged against. So a message inside `raise E(` is an error path that only an exact
error-variant assertion observes, and a return assertion never credits it.
When a side has no bracket evidence (the file does not lex, or there is no
rebuilt old file), a string-to-string edit keeps the no-op reading. Comment and
blank lines inside brackets stay no-ops.

Any other changed non-blank line inside the bracket span of a multi-line
`raise E(` takes the raise's error-path family too (#15246): a non-literal
argument (an f-string, `"msg" % x`, a name), an argument line that closes the
call and so does not lex on its own (`f"msg {x}")`), a nested container line,
a `) from exc` line, or an argument replaced by a comment. Other statements'
non-literal continuation lines are still classified alone. The joined
statement goes through the ordinary shape rules, so a raise whose joined text
holds ` if ... else ` still reads as a predicate. The `match=` message pin
still reads only a plain literal on its own line, so a literal that closes the
call (`"msg")`) is not pinned.

A line wholly inside a multi-line plain string statement is a no-op too, wherever
the statement stands in a module, class or function body (#21335). A line the
string shares with code, an f-string, bytes and an assigned string stay analyzed.
Quotes that an edit puts around code, or takes away from it, are no such string:
the code stops or starts running.

Tests: `tests.rs::a_changed_message_string_on_a_continuation_line_gets_a_probe`,
`tests.rs::a_changed_message_argument_with_a_trailing_comma_is_an_error_path`,
`tests.rs::a_changed_message_argument_with_a_trailing_comment_is_an_error_path`,
`tests.rs::a_bracketed_raise_message_is_not_credited_to_a_return_assertion`,
`tests.rs::an_f_string_raise_argument_on_a_continuation_line_is_an_error_path_not_exposed`,
`tests.rs::an_f_string_raise_argument_stays_weak_under_a_bare_pytest_raises`,
`tests.rs::an_f_string_raise_argument_matches_the_one_line_verdict_under_a_match_pin`,
`tests.rs::a_non_literal_percent_raise_argument_on_a_continuation_line_is_not_exposed`,
`tests.rs::an_f_string_raise_argument_that_closes_the_call_is_an_error_path_not_exposed`,
`tests.rs::a_raise_argument_replaced_by_a_comment_is_an_error_path_not_exposed`,
`tests.rs::a_non_raise_continuation_argument_keeps_its_own_shape`,
`tests.rs::an_unlexable_file_keeps_a_changed_bare_string_quiet`,
`deleted_lines_tests.rs::deleted_string_argument_inside_brackets_is_base_side_evidence` and
`deleted_lines_tests.rs::changed_string_argument_inside_brackets_gets_a_finding`.

A bare string on an explicitly joined line also contributes to the value of
its enclosing expression (#13888). Editing it produces a candidate finding.
Deleting it from a kept statement produces base-side evidence. A backslash in
a comment or a string token supplies no evidence of a join between tokens.
Docstrings and standalone sequences of plain string literals stay quiet.

A bracket-continuation line holding one keyword argument with a literal value
(`stacklevel=3,`: a number, string, `True`, `False` or `None`, with an optional
argument comma or trailing comment) is not a statement on its own either
(#16018). It takes the probe family of its enclosing statement, and the static
limits read that statement, as they would for the same call written on one
line. So a changed `stacklevel=` of a statement-level `warnings.warn(` is a
side effect of an imported call, and a return-value assertion reads it as
`weakly_exposed`, not `exposed`. A keyword continuing `return f(` stays a
returned value. A keyword whose value is a name, a call or a comparison keeps
the line's own reading.

Tests: `deleted_lines_tests.rs::literal_keyword_argument_line_takes_the_call_shape`.

A changed line that only adds one keyword argument with a plain literal value
to a call (#16011), compared token by token as spelled, can bind the same value
as before. That holds when the call can reach at least one workspace
definition and every definition it can reach declares the parameter, past the
call's positional arguments, with a default spelled the same way. An attribute
call reaches methods and never a built-in string or container method name; a
bare call reaches functions, one of them in the changed file; a class of the
callee's name, a `*` unpack and a mock assertion that pins the call's
keywords keep the line's reading. A strong oracle on such a call reads
`weakly_exposed`, with the reason that the argument restates the default, and
the finding carries no missing discriminator. Another value, a name value, an
unknown callee or any other edit on the line, including whitespace inside a
string, keeps the line's reading.

Tests: `default_equal_keyword_tests.rs::a_restated_default_reads_weakly_exposed`,
`default_equal_keyword_tests.rs::a_different_value_keeps_its_reading`,
`default_equal_keyword_tests.rs::only_a_restated_default_of_every_definition_matches`,
`default_equal_keyword_tests.rs::review_controls_keep_their_reading`.

An edit of `x[0]` to `x[-1]`, or the reverse, reads the same element when `x`
is a list of length one (#20916). A strong assertion that would credit it reads
`weakly_exposed`, and the finding asks for no input. The edit must be the only
change of the line. Its statement is the first one under an `if` whose
condition is `len(x) == 1`, alone or joined to others by `and`, and spells `x`
once. A condition after the length test only reads names and constants, and the
statement holds no call beside the read, since either could change the list
under another name. The file mentions `len` only to call it. The function binds `x` once, to a list display or a list comprehension,
is not given it as a parameter, and holds no inner function, class or lambda
that spells it. Any other length, guard or container keeps its verdict: a
one-entry dict has no key `-1`.

A one-line `def` header edit whose only runtime difference is the position of
the positional-only `/` marker (#16011) changes behavior only for a call that
passes a moved parameter by keyword. Unless a related test with a strong
oracle calls the owner with a moved parameter by keyword (by its own name, an
import alias or a module receiver), the edit reads `weakly_exposed` and the
missing discriminator names that keyword call. A call
whose arguments the reader cannot account for (`**options`) does not count as
such a call.
The same holds for a bare `*` and a `/` that change places, as in
`def load(fp, *, kind=float)` to `def load(fp, /, kind=float)` (#20977), when
nothing else in the header differs. A strong related call that passes a
keyword-only parameter by position also keeps the line's reading there, since
only the header with `/` accepts it.

Tests: `positional_only_marker_tests.rs::positional_calls_do_not_expose_a_marker_only_edit`,
`positional_only_marker_tests.rs::a_keyword_call_on_a_moved_parameter_keeps_exposed`,
`positional_only_marker_tests.rs::an_aliased_keyword_call_keeps_exposed`,
`positional_only_marker_tests.rs::marker_only_edits_name_the_moved_parameters`.

A one-line call edit that only drops a forwarded argument (`name=p` or the
last positional `p`) or replaces it with `None`, where `p` is a defaulted
parameter of a free-function owner (#17976), changes behavior only for a call
that passes `p` to the owner. When no test passes `p`, the old line forwards the
owner's default and the new line uses the callee's (or `None`); the tests cannot
tell them apart unless those defaults differ, which the reader cannot know for a
drop. When the owner has related tests and none with a strong oracle binds `p`
(by keyword or position, under the owner's name, an import alias or a module
receiver), the edit reads `weakly_exposed` and the missing discriminator names
the call to add. An owner with no related test keeps `no_static_path`.
A `None` replacement is withheld only when the owner's default for `p` is
literally `None`; with any other default a test that omits `p` already sees the
change and the ordinary reading stands. A call the reader cannot account for
(`**options`) does not count as binding; a keyword-only parameter passed
positionally does not bind. A mock assertion that pins every argument of the
changed call (`notifier.send.assert_called_once_with("bob", urgent=False)`)
sees a dropped argument, so a drop keeps its ordinary reading then; it does not
see a `None` replacement, which keeps the gap. Known residue: a bind in a call
the test does not assert on still counts when the test has a strong oracle elsewhere. Stated
limit: only one-line call edits are read, so a multi-line call edit keeps its
ordinary reading. Methods and every other call edit keep their ordinary
reading.

Tests: `forwarded_param_tests.rs::a_dropped_forward_no_test_binds_reads_weakly_exposed`,
`forwarded_param_tests.rs::a_test_passing_the_parameter_keeps_exposed`,
`forwarded_param_tests.rs::a_forward_replaced_by_none_reads_weakly_exposed_when_the_owner_default_is_none`,
`forwarded_param_tests.rs::a_forward_replaced_by_none_is_not_withheld_when_the_owner_default_is_not_none`,
`forwarded_param_tests.rs::a_positional_bind_keeps_exposed_and_an_omitting_call_does_not`,
`forwarded_param_tests.rs::a_keyword_only_parameter_passed_positionally_is_not_a_bind`,
`forwarded_param_tests.rs::a_kwargs_splat_call_does_not_count_as_a_bind`,
`forwarded_param_tests.rs::a_mock_pinning_the_changed_call_sees_a_dropped_argument`,
`forwarded_param_tests.rs::a_mock_pinning_the_changed_call_does_not_see_a_none_replacement`,
`forwarded_param_tests.rs::only_the_forwarding_shape_matches`.

A one-line `return`, `if` or `elif` condition whose only edit swaps its one
top-level `and` for `or`, or back (#16203), changes the result only for inputs
where the two operands disagree. Each operand must be a parameter (in an
`if` or `elif` only, since `return a or b` returns an operand rather than its
truth value), `not` a parameter, or one comparison between parameters, scalar literals and unrebound
module constants, and each parameter must be one the body never rebinds. When
every strong related call resolves both operands and gives them the same truth
value, the edit reads `weakly_exposed` and the missing discriminator names a
call where the operands differ. A call the reader cannot resolve, or no
resolved call at all, leaves the reading to the other rules. Such a swap moves
no comparison boundary, so the changed-predicate boundary rule does not read
its comparisons.

Tests: `connective_swap_tests.rs::agreeing_operands_do_not_expose_an_and_or_swap`,
`connective_swap_tests.rs::a_call_with_disagreeing_operands_keeps_exposed`,
`connective_swap_tests.rs::an_unresolved_call_keeps_exposed`,
`connective_swap_tests.rs::a_float_operand_is_read_by_its_represented_value`,
`connective_swap_tests.rs::an_if_condition_with_a_module_constant_reads_agreeing_calls`,
`connective_swap_tests.rs::only_a_lone_connective_swap_between_simple_operands_is_read`.

A one-line `return`, `if`, `elif` or `while` condition that is one chain of a
single top-level connective, where the edit rewrites exactly one operand or
adds or drops exactly one (#18855, #18856), changes the result only for a call
that activates that operand. When every strong related call either lets an
unchanged operand to its left decide the chain (truthy under `or`, falsy under
`and`), so the edited operand is never evaluated, or gives the old and the new
chain the same truth value (an added `and not gnu` under `gnu=False`), the
edit reads `weakly_exposed` and the missing discriminator names the whole input
that separates the versions: the edited operand differs and every other operand
is neutral. Operands are read as the connective-swap rule reads
them, plus `<parameter>.startswith("lit")` and `<parameter>.endswith("lit")`
on a plain string argument. Under `return`, equal truth counts as an equal
result only when every operand is a comparison, a `not` or such an affix test.
The chain is read the same inside `bool(...)`, `not (...)` or plain parentheses
that hold the whole expression on both sides of the edit (#21863), as in
`return bool(a or b == 2)`. Under `bool` and `not` only the chain's truth leaves
the owner, so equal truth is an equal result whatever the operands are. An edit
that adds, drops or changes the wrapper is not read, nor is any chain in
`bool(...)` when the module may rebind `bool`: each `bool` it spells must be an
annotation, a call, or a read inside a call or on the right of an assignment.
Because a plain `assert` pins a bool, a related call beside a weaker assertion
counts for a wrapped chain too, even one whose result nothing checks, and a path
to the owner whose inputs are not shown (a helper, an alias, `map`, a mention
without a call) leaves the reading alone. So does a related test file that
imports anything besides the owner's module, the standard library and pytest,
or that a fixture serves, since that code may pass an input too. So does a test
in another file that imports the owner's module as a whole or with `*`, or any
module whose imports lead to it, since a method or a table there may call the owner. A path
that no plain import shows (an import under a module-level `try`,
`pytest.importorskip`, a subprocess) is not seen (#22016). Nor is
an alias of the owner inside a test-support file (#22149). A module's own
`__getattr__` that leads back to the owner keeps the reading. A class of the module
hides nothing when it is only defined and no test names it (#22099): it has no
base but `object` or a plain exception, and no decorator but `dataclass`. Where
nothing in the module but the owner leads to the owner, its classes and
functions may also be named outside functions, as in `MAIN = Conf(4)` or a
`conf: Conf` annotation. Otherwise such a mention keeps the existing reading,
since a decorator may keep a function that calls the owner, and so does a test
that names a definition which leads back to the owner.
So does an owner that names a class which leads back to it: a property or an
operator may run the owner again. A test may build an object of a class that
does not lead to the owner and call its methods. A method owner keeps the
existing reading, since a test may hand its object to code of another module.
Where only
truth matters and an operand is not a bool, the advice asks for inputs where
exactly one of the two operands is true.
When both operands compare the same plain name with a whole number, the advice
names a number at which they differ instead: `total > 100` to `total >= 100`
asks for a `total` of 100 (#23265).
The rule only withholds: a mixed chain, a conditional expression, an operand
it cannot read on the way, or no resolved call at all, leaves the reading to
the other rules.
When the edited operand compares receiver state inside a
compound condition (#18217), that rule's reading stands and no repair card
names the operand, because no test input binds it.
The same holds where the boundary rule names no input, such as a condition of
several comparisons (#13790): its reason stays, and `ripr agent repair` refuses
on it.
Where the whole-condition reading above (#18203) finds the same edit unnoticed,
this rule words the finding, because it names the operand and the input that
reaches it; the class is the same under both.

When an earlier guard sends every strong related call away before the
chain, the reason names that guard (#22311). With mixed or uncertain passage,
the reason describes what the inputs do if the call reaches the chain.
The operand finding keeps its `weakly_exposed` class and stage states,
including inside `bool(...)`. It keeps the input that separates the chains
unless the guard reader can name no input that runs the changed line
(RIPR-SPEC-0260). In that case it offers no missing input or repair card.

Tests: `crates/ripr/tests/python_operand_activation.rs::an_operand_edit_is_noticed_only_by_a_call_that_activates_it`,
`crates/ripr/tests/python_operand_activation.rs::an_operand_inside_a_wrapped_chain_is_read_like_a_plain_one`,
`crates/ripr/tests/python_operand_activation.rs::a_wrapped_operand_asks_for_a_different_truth`,
`crates/ripr/tests/python_operand_activation.rs::a_wrapped_operand_reached_through_another_module_keeps_credit`,
`crates/ripr/tests/python_operand_activation.rs::a_skipped_operand_on_receiver_state_offers_no_repair_card`
and
`crates/ripr/tests/python_operand_activation.rs::a_skipped_operand_beside_another_comparison_keeps_the_repair_refusal`.
Fixtures: `python_operand_or_never_evaluated`, `python_operand_and_added_true`
(both stay `weakly_exposed`) and the credited control
`python_operand_and_added_false`.

A one-line edit whose only change picks another `strip`, `lstrip` or `rstrip`
on a parameter with no arguments, or another literal digit count in
`round(<parameter>, <int>)` (a negative count rounds to tens and coarser; the
count's sign is read on each side, so an edit that adds or removes the `-` is
still one edit), or
flips the literal `reverse` flag alone on one `sorted(<parameter>)` or
`<parameter>.sort()` call with no other argument (#16203), changes the result
only for a string with whitespace on a side one version keeps, a number the
two counts round differently (an int spelling is read by exact decimal
half-to-even rounding, a plain decimal float spelling likewise, except that
Python rounds a float by the double it names, which can lie on either side of
a decimal tie, so a float spelling on an exact tie at either count is not
read; a count whose place lies past the value's leading digit rounds the value
to zero; the reading stays within 15 significant digits, a spelling of 48
digits and counts within ±20, and a number beyond those bounds, or in
scientific notation, is not read, so the gate does not apply to it), or a
collection holding
two different elements,
where two scalars agree only as Python compares them: an int spelling is the
exact number and a float spelling is the nearest representable double, so
above `2^53` `9007199254740993` and `9007199254740993.0` are unequal while
`9007199254740992` and `9007199254740993.0` are equal. The parameter must be one the body never
rebinds; for a sort, the changed line must also be the start of the first
top-level body statement that names the parameter, and name it once, so the
sort sees the collection the test passed. A body statement holding a
non-ASCII character in code, outside strings and comments, may spell the
parameter under Python's NFKC normalization or a confusable, so the
first-mention scan abstains for that parameter and the sort gate does not
fire (#16221). The scan also abstains for a statement the text reader
cannot follow to its end (a single-line f-string whose quote pairing cannot
be followed, or a field of a triple-quoted f-string it cannot prove closed),
because a mention of the parameter after that place would be missed. The gate does not read a recursive owner (its own call can
hand it an argument no test passes), an owner whose file rebinds `round`
or `sorted` anywhere (the bare call may be that other function), or a
changed line inside a multi-line string (its text is data). For a sort,
only a display the call itself spells is read, not a parametrize case
value the test may change in place. When every
strong related call binds the parameter to a plain literal the rule
evaluates (a quoted string without escapes, an int or decimal float within
the bounds above, or a list, tuple or set display of scalars that the call
itself spells, where a string element with an escape is compared as spelled,
so two spellings of one text are two elements) and both
versions give the same result, the edit reads `weakly_exposed` and the
missing discriminator names an input the two versions treat differently; the
messages say only that no related call is seen to pass it, not that the
versions agree on every input. For a `round` count the message names a value
the two counts round differently, never a wider set such as a number with
more digits than the smaller count keeps, and it gives an example only when
the same rule finds one the counts round differently inside the bounds
above. A call the reader cannot resolve, an unreadable literal, or no
resolved call at all, leaves the reading to the other rules.

The same gate reads a one-line edit that changes only the literal fallback of
`<parameter>.get(<literal key>, <literal>)` (#16203): the result differs only
for a dict without the key. As for a sort, the changed line must start the
first top-level body statement that names the parameter and name it once, and
a parametrize case value is not read. When every strong related call binds the
parameter to a dict display the call spells whose keys are all scalar
literals, and each such dict holds the key, the edit reads `weakly_exposed`
and the missing discriminator names a dict without the key. A key matches by
Python equality in any key order; a float key, or a comparison the reader
cannot settle with no other key matching, leaves the call unread. The key and
both fallbacks must be literals other than f-strings, and the two fallbacks
must differ in value.

The same gate reads a one-line edit inside an expression Python never
evaluates for the inputs the related calls pass (#17965,
`unevaluated_expression.rs`). The line is `return <expr>` or
`<name> = <expr>`, and its text is the same outside one of two parts:

- the scalar literal fallback of `<parameter>.get(<key>, _)`,
  `.pop(<key>, _)` or `.setdefault(<key>, _)`, with a literal key or an owner
  parameter as the key, and of `next(<iterator>, _)`,
  `max(<iterable>, default=_)` and `min(<iterable>, default=_)`. It is skipped
  when the dict holds the key, or when the iterable yields an element;
- the element (for a dict, the key or the value) of a list, set or dict
  comprehension or a generator expression. It is skipped when the first
  loop's iterable is empty, or when its filters, unchanged by the edit, reject
  every element.

The iterable is an owner parameter, or `iter`, `sorted`, `reversed`,
`enumerate`, `.keys()`, `.values()` or `.items()` of one. When every strong
related call spells that collection as a display of scalar literals (or a plain
string) at the call and skips the edited part, the edit reads
`weakly_exposed` and the missing discriminator names the input that reaches
it. As for `.get`, the changed line must start the first top-level statement
that mentions the parameter, a parametrize case value is not read, and
nothing else Python evaluates on the line may mention it. A filter is read
only when it holds literals, names, comparisons and operators. A computed
fallback is never read, because Python evaluates it even when the call
ignores it. A walrus, `yield` or `await` on either line, a rebound builtin, a
lambda body, a line inside an enclosing block and an edit to the filter
itself leave the reading to the other rules.

Tests: `python_unevaluated_expression.rs::an_edit_no_call_evaluates_is_not_credited`,
`python_unevaluated_expression.rs::an_edit_a_call_may_evaluate_keeps_its_credit`.

Two edits of an `argparse` command are read closed as well (#20394). The
function must build one local parser with a plain `argparse.ArgumentParser(..)`
and use it only for `add_argument`, `parse_args`, `parse_known_args`, `error`
and `exit`, and every path a test takes to the function must be a direct call
in a test. A closing `if __name__ == "__main__":` block is set aside unless a
test names `runpy`, `subprocess` or `__main__`.

- An edit of only the `default=` value of an option reads `weakly_exposed` when
  every strong related call passes the option in a written argument list
  (`["--maxkb", "9"]`, `["--maxkb=9"]`) before any `--` and none asks for the
  help text. The missing discriminator names an argument list without the
  option. `append`, `extend` and `count` start from the default, and a custom
  action may, so they are not read; nor is a parser that also uses
  `REMAINDER`, or a function that reads its argument parameter anywhere else.
- An edit of only the string in `parser.error("..")` reads `weakly_exposed`
  when no related test may read standard error: none names a capture fixture,
  a standard stream, a patch or `ArgumentParser`, or requests a fixture ripr
  does not know. The missing discriminator names the new text on standard
  error.

Tests: `call_variant_tests.rs::inputs_without_trailing_whitespace_do_not_expose_strip_to_lstrip`,
`call_variant_tests.rs::an_input_with_trailing_whitespace_keeps_strip_to_lstrip_exposed`,
`call_variant_tests.rs::inputs_within_the_smaller_digit_count_do_not_expose_a_round_change`,
`call_variant_tests.rs::a_literal_both_counts_round_alike_does_not_expose_a_round_change`,
`call_variant_tests.rs::an_input_with_more_decimals_keeps_a_round_change_exposed`,
`call_variant_tests.rs::a_negative_count_agreeing_input_does_not_expose_a_round_change`,
`call_variant_tests.rs::an_example_the_reader_cannot_read_is_left_out_of_the_message`,
`call_variant_tests.rs::the_missing_check_names_an_input_the_counts_round_differently`,
`call_variant_tests.rs::every_example_is_an_input_the_counts_round_differently`,
`call_variant_tests.rs::a_count_that_changes_its_sign_is_read_as_one_edit`,
`call_variant_tests.rs::a_sign_added_to_a_count_is_read_as_one_edit`,
`call_variant_tests.rs::a_negative_count_off_grid_input_keeps_a_round_change_exposed`,
`call_variant_tests.rs::a_recursive_owner_keeps_the_entry_rows_from_reading_agreement`,
`call_variant_tests.rs::a_line_inside_a_multiline_string_is_not_read_as_a_call`,
`call_variant_tests.rs::an_unrelated_non_ascii_string_does_not_block_the_sort_reading`,
`call_variant_tests.rs::an_unread_argument_keeps_its_reading`,
`call_variant_tests.rs::only_a_strip_side_or_round_digits_edit_on_a_name_is_read`,
`call_variant_tests.rs::agreement_follows_python_strip_and_round`,
`call_variant_tests.rs::lists_without_two_different_elements_do_not_expose_a_sort_direction_flip`,
`call_variant_tests.rs::a_list_with_different_elements_keeps_a_sort_direction_flip_exposed`,
`call_variant_tests.rs::a_list_python_compares_unequal_keeps_a_sort_direction_flip_exposed`,
`call_variant_tests.rs::a_list_python_compares_equal_does_not_expose_a_sort_direction_flip`,
`call_variant_tests.rs::an_unread_list_keeps_a_sort_direction_flip_exposed`,
`call_variant_tests.rs::a_list_the_body_changes_before_the_sort_keeps_its_reading`,
`call_variant_tests.rs::a_list_the_body_changes_where_the_text_reader_stops_short_keeps_a_sort_direction_flip_exposed`,
`call_variant_tests.rs::only_a_lone_reverse_flag_flip_on_a_named_sort_is_read`,
`call_variant_tests.rs::sorting_agrees_only_without_two_different_elements`,
`call_variant_tests.rs::a_module_round_or_sorted_keeps_its_reading`,
`call_variant_tests.rs::a_module_that_defines_round_is_not_read_as_the_builtin`,
`call_variant_tests.rs::a_parametrized_list_keeps_a_sort_direction_flip_exposed`,
`call_variant_tests.rs::a_recursive_owner_keeps_its_reading`,
`call_variant_tests.rs::a_call_shaped_line_inside_a_multiline_string_is_not_read_as_a_call`,
`call_variant_tests.rs::a_prior_use_spelled_with_a_normalized_identifier_keeps_the_sort_exposed`,
`call_variant_tests.rs::an_exact_tie_rounds_to_the_even_digit`,
`call_variant_tests.rs::a_count_past_the_leading_digit_keeps_a_round_change_exposed`,
`call_variant_tests.rs::a_float_on_a_decimal_tie_keeps_a_round_change_exposed`,
`crates/ripr/src/analysis/language/python/boundary/literals_equal_tests.rs::an_int_spelling_its_float_spelling_above_two_to_the_53rd`,
`crates/ripr/src/analysis/language/python/boundary/literals_equal_tests.rs::a_float_spelling_is_the_nearest_double_not_its_digits`,
`call_variant_tests.rs::dicts_holding_the_key_do_not_expose_a_get_fallback_change`,
`call_variant_tests.rs::a_dict_without_the_key_keeps_a_get_fallback_change_exposed`,
`call_variant_tests.rs::an_unpacked_dict_keeps_a_get_fallback_change_exposed`,
`call_variant_tests.rs::only_a_lone_literal_fallback_edit_on_a_named_get_is_read`,
`call_variant_tests.rs::dict_keys_are_read_only_from_a_literal_display`,
`call_variant_tests.rs::a_held_key_is_read_whatever_the_dict_key_order`,
`call_variant_tests.rs::a_parametrized_dict_keeps_a_get_fallback_change_exposed`.

The same gate reads a one-line edit that changes only the string key of
`<name>.get(<key>)`, `<name>.get(<key>, <fallback>)` or
`<name>.pop(<key>, <fallback>)` (#20684): the result differs only when the
mapping holds one of the two keys. `<name>` is either a parameter, read under
the conditions of the fallback edit above, or the owner's `**` parameter. For
the latter, the keys are the keywords a call passes beyond the named
parameters, so a parametrized call is read too; the owner must have no
decorator other than `@classmethod` or `@staticmethod` and no nested
definition or lambda, and its body may only read the mapping, take keys out
of it, unpack it with `**`, or test it. When no strong related call supplies
either key, the edit reads `weakly_exposed` and the missing discriminator
names both keys. A call that hides its keywords (`f(1, **opts)`) leaves the
reading to the other rules. Known gaps, still `exposed`: a call that passes
the old key with the value the lookup falls back to, and a dict the test
binds to a name first.

Tests: `changed_key_tests.rs::a_key_no_call_supplies_is_not_exposed`,
`changed_key_tests.rs::a_call_that_supplies_either_key_keeps_the_credit`,
`changed_key_tests.rs::a_key_the_reader_cannot_place_keeps_the_credit`,
`changed_key_tests.rs::only_a_lone_string_key_of_a_lookup_with_a_fallback_is_read`.

The same gate reads a one-line edit that drops the default of a whole-line
`next(<iterator>, <literal>)` statement, to `next(<iterator>)` or
`next(<iterator>, )` (#18201). The result differs only once the iterator is
exhausted, so reach plus an exact oracle is not evidence the edit is noticed.
Unlike the sibling variants, the finding is withheld (`weakly_exposed`, missing
check naming an input that exhausts the iterator) unless a strong related call
provably exhausts it: the owner must be straight-line code binding the
iterator by `a, b, c = tee(<param>[, n])` (`itertools.tee`, with as many
targets as `n`, or two when `n` is omitted) or `it = iter(<param>)`, followed only by `next(<iterator>, <scalar>)`
statements before the changed one, with `<param>` a stable parameter named
once at the binding, and a strong call must bind `<param>` to a list, tuple or
set display of scalar literals whose written count (duplicates included, an
upper bound on the iterator's length) is no more than the count of earlier
`next` calls on that iterator. An unread owner shape, a parametrized
or non-display input, or no strong row leaves the edit withheld. `next` and
`iter` must be the builtins.

Tests: `call_variant_tests.rs::a_dropped_next_default_is_one_call_variant`;
fixtures `python_dropped_next_default` (`weakly_exposed`),
`python_dropped_next_default_exhausting` (`exposed`),
`python_dropped_next_default_tee_mismatch` (`weakly_exposed`) and
`python_dropped_next_default_duplicates` (`exposed`).

## Changed Range Header Amendment (#12948)

A strong exact-value assertion on an owner does not establish that a changed
`range(...)` header affects that call. An empty range, or an added iteration
whose contribution is zero, can leave the returned result unchanged.

The Python adapter retains existing oracle credit for a changed bare `range`
header only when a strong related literal-input call establishes distinct old
and new integer sums in this closed owner shape: initialize one accumulator to
zero, iterate a bare `range` with one to three readable integer arguments,
perform only `acc += item`, then return `acc`. The range builtin and bound
parameters must remain intact. Literal bounds and the existing bounded integer
offset reader are supported; checked arithmetic refuses overflow without
walking or allocating the range.

The witness must be the selected assertion's direct owner call, compared with an
integer literal by plain equality or unittest `assertEqual`. Discarded calls,
assertion messages, nested calls and comparisons between calls do not supply
the witness; partial or multiline row excerpts remain unresolved.

The expected signed integer must equal one of the modeled old/new sums; an
assertion that fails for both results is not a discriminator. Test-side writes
to `range`, including dynamic or foreign attribute writes, withhold credit.
The test body must reach its selected top-level assertion without another
assertion or unknown effect; only inert literal bindings and modeled owner
calls are admitted around that assertion. A preceding failing assertion,
exceptional argument or destructuring failure cannot lend a witness.

Calls must bind every declared parameter with a known scalar value or literal
default. Excess, duplicate, unknown or positional-only keyword arguments,
missing required parameters and unsupported argument forms withhold credit.
Computed defaults or annotations are outside the closed owner model.

Every range-bound input must retain its integer type before offset
normalization. Integral-valued floats such as `3.0` still raise `TypeError`
in Python range; decimal equality normalization cannot turn them into integer
witnesses. This check covers all arguments of both headers and every modeled
call, including prior calls in the selected test. Unused scalar parameters
need not be integers, and the existing supported-expression boundary remains.

The old-body witness is the existing `sole_line_replacement` fact: the
production file contains exactly one added line replacing one removed line at
the same coordinate. Other production edits keep the header unresolved.
Applicability uses the native For iterator's line span, so changed interior
lines of multiline headers and wrapped iterators fail closed rather than
bypassing the model. Only bare single-line range replacements are evaluated.

In a multi-line production diff, a For/AsyncFor header that becomes a
different header also withholds credit from every other changed finding on
that same qualified owner, including removed-only evidence. A sibling accumulator or return edit can
cancel the apparent range difference; the generic owner-name exact oracle
cannot establish the combined old/new result. Header ownership comes from
the narrowest native source owner before quiet-line filtering. Old headers
use reconstructed old-source coordinates and retained qualified symbols,
never a deletion insertion point that may belong to the next function.
Independent and enclosing owners do not inherit a nested helper's limit;
ambiguous repeated qualified definitions conservatively share it.

Headers that a multi-line diff only adds, removes or moves (the same header
text on both sides, at any depth) change no iteration in place (#21212). The
other changed lines of that owner are read as if no header had changed, and
the reading is used only when it is `exposed`. Any other class stays
`static_unknown`, because the added iteration leaves a claimed gap undecided.
The header lines keep their own limit. A partly changed multi-line header, and
a diff without the old source, count as a replaced header.

A function the diff adds has no old iteration, so the reason must not name one
(#21869). As beside an added loop, a strong oracle's credit stands and a claimed
gap does not: every other changed line of the function stays `static_unknown`,
with a reason that says the loop is not followed. The gaps were measured before
this was settled: in five commits of packaging and click, breaking a line that
would have read `weakly_exposed` or `no_static_path` made the project's tests
fail for 72 of 79 lines. When a loop header of the new function spans several
lines, no line is credited either: whether a test enters such a loop is not read,
and a test that passes an empty list would earn credit for a body it never runs.

A function is new when the old file parses and defines no function or class of
that name in any block, `if` and `try` included. Owner names leave outer classes
and functions out (`Inner.total` for `Outer.Inner.total`), so an old definition
that could carry the name in such a short form makes the function an existing
one. Module-level lines are new when the old file holds no statement.

Only a `for` or `async for` statement is a loop header. A wrapped comprehension
line or a string line that begins with `for` puts no limit on the other lines
of its function (#21869).

A strong test that passes a local bound once to an empty list, tuple, dict or
set, and used nowhere else, passes the empty display itself, so a line inside
a loop over that parameter earns no credit from it.

Without that witness, the change carries `unsupported_syntax`, unknown
infection and a non-exposed classification. Missing old text, unreadable
inputs, zero steps, rebinding, other loop bodies and unavailable owner source
remain unresolved. This does not add a repair-packet producer or change the
packet validator. The Rust range-bound producer in RIPR-SPEC-0370 remains a
separate proposed contract.

## Both Sides Agree at the Limit Amendment (#21910)

A clamp gives the same result on both sides at its limit: with
`if n > top: return top` followed by `return n`, a call with `n == top`
returns the same number with the guard, without it and with the limit moved
by one. Such a call does not check the comparison. The finding stays
`weakly_exposed`, names no missing discriminator and offers no repair, so a
receipt cannot call the gap closed for that input. The reading needs an `if`
or conditional expression whose whole condition is one ordering of two plain
operands, and whose two sides return, or bind to one name, values that read
the same once the operands stand for each other. `n = top` with no `else` is
the same clamp. Any other shape keeps its reading, and so does an owner that
spells the comparison anywhere else (`over = n > top`).

When the edit moved a literal limit (`n > 10` to `n > 20`), the input between
the two limits still tells the versions apart (#18250): a call there keeps its
credit, a call at the new limit earns none, and a missing input is asked for
beside the new limit. Otherwise ripr does not yet read an input past the
limit, and says so.

## Calls Back Into the Owner Amendment (#19548)

The activation rules read the strong related test calls as the inputs the
changed line sees: the predicate boundary, a guarded arm, a `match` arm, a
conditional-expression arm, a nested call under a parent guard, membership
members, a single-operand test swap, an `and`/`or` swap, a removed term and a
local closure argument, changed `match` alternatives. That reading holds only
while every run of the owner starts at a test call. An owner that runs again inside one test call sees an
argument no test spells:

```python
def fee(n):
    if n == 0:
        return fallback()
    if n > 100:
        return 2
    return 1

def fallback():
    return fee(100)
```

`fee(0)` evaluates `n > 100` at `n == 100`, so tests that call `fee(0)`,
`fee(5)` and `fee(500)` tell `>` from `>=`. A function that calls itself is
the same case: `count(5)` over `1 + count(n + 1)` meets every value up to the
stop condition.

A textual reading of the owner's file marks such an owner
(`owner_reentry.rs`): the owner calls itself, or it calls, directly or through
other functions of the file, a function that calls it. Only a call spelled as
code counts, not one in a string or a comment, and only in a form that names
the called function:

- a function outside a class: its bare name followed by `(`;
- a method: `Class.name(` anywhere, or `self.name(` / `cls.name(` in a method
  of the same class;
- `__init__`, `__new__` and `__post_init__`: also the bare `Class(`.

`super().name(`, a call on any other receiver (`self._items.get(`), a bare
call inside a method to a name the method shares (`round(self.v)`), a bare
call to a name that is a parameter of the caller, a call to a nested function
from outside the function that holds it, and a call inside a lambda body on
the lambda's own line name no function here; the code after the lambda body
still counts. A function that only calls the owner, with no call path from
the owner to it, is not a cycle and changes nothing. A walk that visits more than
64 functions stops and answers "no". The mark is found per classification and
is not stored with the file's facts.

For a marked owner:

- the shared reader of strong test calls reports a gap, so each rule that
  needs every strong input declines and the finding keeps the verdict the
  other rules give;
- the predicate boundary rule reports a miss that names an input to add as
  unresolved instead, with the reason that the owner may run again inside a
  test call, and names no input. A call read on the boundary still credits. A
  miss that names no input (a predicate the rule cannot read, a test call it
  could not place) and a changed `!=` comparison stay as they are;
- the membership rule, which otherwise tolerates an unread test call and says
  so, declines;
- the changed `match` alternatives rule declines when no test call witnesses
  the edit;
- the whole `match` arm rule (#16300) declines when no test call witnesses
  the added or removed arm;
- the nested-call rule declines when the enclosing function is marked;
- a removed line is classified with the mark read from the new file.

Readings that credit on one witnessing test call read the test calls as
written, since a second run takes no witness away: the `match` alternatives
witness, the entered-guard credit, and the changed range header rule (#12948),
which reports an unknown and keeps doing so.

Limits that leave the earlier reading in place: a cycle through another
module; a call through an alias, a lambda, a stored attribute or a base class;
the owner handed on as a value (`apply(fee, 100)`); a method Python calls for
an operator or a builtin (`self + x`, `len(self)`); recursion through another
object (`self.left.depth()`); a decorator that calls the function again; a
cycle longer than the walk's budget.

Limits the other way, where a call is read though it may not run inside the
test call and the rules then decline: a call written in a nested function the
caller only defines or hands on (a callback), a bare call to a name a local
assignment has rebound, a call in a default argument or a decorator
expression, a call in a lambda body continued on a later line, and
`self.name(` between two classes that share their innermost name.

Tests:
`owner_reentry_tests.rs::a_call_back_into_the_owner_withdraws_the_missing_input_gap`,
`owner_reentry_tests.rs::a_caller_that_closes_no_cycle_leaves_the_gap`,
`owner_reentry_tests.rs::the_range_rule_keeps_its_unknown`,
`owner_reentry_tests.rs::the_boundary_reason_names_the_second_run`,
`owner_reentry_tests.rs::a_walk_past_its_budget_leaves_the_gap` and
`owner_reentry_tests.rs::a_call_form_names_the_function_it_calls`.

## Nested Route-Client Fixture Amendment (#14141)

A route client built by a fixture over one of its parameters
(`def client(items_app): return TestClient(items_app)`) is identified
through the fixture that supplies that parameter, transitively, up to
four hops. A dependency resolves from the requesting test's scope first
(its module, then the conftest chain from there), as pytest resolves a
fixture dependency for the test that ultimately requests it, falling back
to the requesting fixture's file and its conftest chain. A dependency the
test directly parametrizes is supplied by pytest rather than by its
fixture, a parameter with a default is never injected, and pytest's fixture
argument reader skips a positional-only parameter, so any of the three ends
the chain. The same reader decides whether a test itself takes a fixture as a
parameter: a positional-only or defaulted parameter of a test is not a fixture
request, so a fixture does not resolve a limit for such a test and the
route-client chain is not walked for it. Every `return` or `yield`
of a supplying fixture counts under
any spacing Python allows, including a bare exit and an exit whose value
starts with punctuation (`return[other]`, `yield+x`) and a parenthesized yield
(`held = (yield other)`); only a name that starts with the keyword
(`returns = ...`) is not an exit. An exit that does not
return the same plain name, a rebound, cyclic or over-cap link, or an
unresolved dependency leaves the application unidentified and earns no
oracle credit. A link's parameter is rebound by every statement that
binds the name, a `case` capture included (`case base_app:` binds
`base_app`), and such a link ends the chain.

Tests: `route_identity_tests.rs::a_nested_fixture_client_over_the_owners_app_is_identified`,
`route_identity_tests.rs::a_nested_fixture_client_over_a_rival_app_does_not_relate`,
`route_identity_tests.rs::a_two_hop_nested_fixture_client_is_identified`,
`route_identity_tests.rs::nested_fixture_chains_that_cannot_be_read_stay_unidentified`,
`route_identity_tests.rs::a_test_module_app_override_wins_over_the_conftest_app_fixture`,
`route_identity_tests.rs::a_directly_parametrized_app_dependency_is_not_followed_to_its_fixture`,
`route_identity_tests.rs::a_defaulted_app_parameter_is_not_a_fixture_request`,
`route_identity_tests.rs::a_positional_only_app_parameter_is_not_a_fixture_request`,
`route_identity_tests.rs::a_parenthesized_yield_counts_as_an_exit`,
`route_identity_tests.rs::a_test_parameter_pytest_does_not_inject_does_not_start_the_chain`,
`route_identity_tests.rs::a_case_capture_that_rebinds_the_app_parameter_stops_the_chain`,
`literal_fixture_tests.rs::a_positional_only_test_parameter_is_not_a_fixture_request`,
`route_identity_tests.rs::an_exit_whose_value_starts_with_punctuation_fails_the_chain_closed` and
`route_identity_tests.rs::an_exit_the_reader_cannot_use_fails_the_chain_closed`.

## Owner Re-entry Amendment (#19538)

The rules that withhold `exposed` because every strong related call passes an
input both versions treat alike (a changed numeric literal, #16973, and the
call-variant edits of #16203) read only the inputs a test spells. When the
owner calls a function of its own module that calls the owner back, the
changed line runs again on another input: `months(1)` returns
`default_months()`, which returns `months(137)`.

Those rules therefore do not apply when the owner reaches itself through the
functions of its module: the module's top-level functions and the methods of
its top-level classes, starting from the owner's body, recursion included. A
call is read from the tokens: a bare `name(`; `recv.name(` on any receiver when
a method has that name; for a module function, `mod.name(` whose receiver
chain starts at a name one of the module's imports binds; and an f-string
replacement field that spells `name(`. The finding then keeps the verdict the
other rules give. A method of another object (`"a-b".count("-")`,
`text.count(sep)`), a mention in a comment, string literal or f-string text
outside a field, and a caller of the owner that the owner never reaches do not
stop the rules. Such a caller is a helper, which the existing caller scans read
through its own tests.

A class in the owner's module and a test of another function in the same test
file do not stop these rules by themselves (#23150). They do under the
conditions given for a wrapped operand (#22099): the class or function leads
back to the owner and a test names it, or a test of another file may reach the
owner through it. A `raises` that is handed the function
(`pytest.raises(TypeError, total, None)`) stops them, since its input is not
among those read.

These rules read the calls of the tests with a strong assertion. A related test
with a weaker one (`assert not total(3)`) stops them, unless it is shown to pass
on both versions: every input it passes gives the same answer on both, or each
of its calls stands alone, stands in a check that any value passes
(`is not None`, `isinstance`), in an `assert` that comes out alike for the old
and the new result, or alone under a `raises` for `ValueError`, `TypeError` or
`KeyError`. The checks of `unittest` (`self.assertLess(total(3), 9)`) are read
as the `assert` they stand for. In a `for` loop or an `all(..)` over `range(..)`
of numbers or a written list, each value is tried.

Limit: a function of another module that the owner calls and that calls the
owner back is not seen, nor is a call through a module fetched at run time
(`sys.modules[__name__].owner(...)`, `importlib.import_module(...).owner(...)`),
through a variable bound to the module (`lib = src.lib`), or through an alias
the module imports for its own function (`from src.lib import owner as
other`). A function passed as a value (`map(fallback, xs)`), a class whose
constructor or property calls the owner, and a `def` nested in a block other
than a class body are not read as call-graph edges. An owner whose own `def`
is not among the module's top-level functions and top-level class methods (a
`def` inside an `if` or another function) keeps the other rules' verdict,
since its calls cannot be walked. For a method owner, `recv.name(` on any
receiver counts, so a reached function that calls a same-named method of
another object also keeps that verdict.

Tests:
`constant_arithmetic_tests.rs::a_module_function_that_calls_the_owner_back_keeps_the_exposed_verdict`,
`constant_arithmetic_tests.rs::only_a_call_back_from_a_function_the_owner_calls_keeps_exposed`.

## Route Factory and Router Inclusion Amendment (#14144, #14145)

A route client may name the route's application indirectly. Two module-level
shapes are read, each as a fact of the module that writes it, and tied to a
route owner's decorator receiver by a workspace pass (`route_apps.rs`):

- A factory: a plain, undecorated, synchronous module-level `def NAME():`
  with no parameters and no `yield`, whose every `return` is the same name,
  which the function does not rebind and the module binds exactly once (by
  assignment, or by `from M import X`). A client built over a no-argument
  call of that factory (`TestClient(build_app())`, `TestClient(app=build_app())`),
  in the test body or in the client fixture, is the factory's application
  when the test or fixture imports the factory from the factory's module
  under its own symbol and does not rebind the name. A factory that is a
  fixture parameter, a method, a call with arguments, or a factory whose
  returned application is not the owner's (another module's `app`) leaves the
  client unidentified.
- An inclusion: a module-level statement `APP.include_router(ROUTER)` whose
  router is a plain name the module binds once and whose application is a
  name bound once. It identifies a client over `APP`, imported from that
  module under its own symbol, as the owner's own only when the router is
  defined in the owner's module by a call of FastAPI's `APIRouter` (the
  unaliased `from fastapi import APIRouter`, or `fastapi.APIRouter` under
  `import fastapi`) with no prefix (no `prefix` or `url_prefix` keyword, no
  positional or `*`/`**` argument); any other constructor or factory
  (`router = build_router()`) may return a router that already carries a
  prefix, the workspace includes that router exactly once, and no module
  spells `include_router` anywhere this read does not bind (inside a
  function or a conditional, over a dotted or computed router, with a
  computed prefix or a `**` argument, or as a string a `getattr` may read; a
  `def include_router` is not an inclusion). A literal `prefix="/v1"` moves the
  route: only a request to `prefix + path` is identified, and a request to
  the decorator's own path through that application stays unidentified.
  Other keywords (`tags=`, `dependencies=`) leave the path alone. Nested
  router-in-router inclusion and Flask's `register_blueprint` are not read.

Either alias only widens identity from unidentified to own; it never
overrides a rival reading. Route-response credit is unchanged: the
workspace's `include_router(` marker still withdraws it, so an exact
response assertion through an included router reads `weakly_exposed`.

Tests: `route_apps/tests.rs::a_client_over_the_routes_own_factory_is_identified`,
`route_apps/tests.rs::a_client_fixture_over_the_factory_is_identified`,
`route_apps/tests.rs::a_factory_the_reader_cannot_settle_leaves_the_client_unidentified`,
`route_apps/tests.rs::a_rebound_or_foreign_factory_is_not_identified`,
`route_apps/tests.rs::a_factory_in_another_module_returning_the_imported_app_is_identified`,
`route_apps/tests.rs::a_client_over_the_application_that_includes_the_router_is_identified`,
`route_apps/tests.rs::an_application_that_does_not_include_the_router_earns_no_credit`,
`route_apps/tests.rs::a_prefixed_inclusion_matches_only_the_prefixed_path`,
`route_apps/tests.rs::an_inclusion_the_reader_cannot_settle_fails_closed`,
`route_apps/tests.rs::a_definition_of_include_router_is_not_an_inclusion`,
`route_apps/tests.rs::a_router_from_an_unknown_constructor_or_factory_is_not_read_as_unprefixed` and
`route_apps/tests.rs::the_alias_pass_records_each_kind_for_its_receiver`.

## Returned Comparison Amendment (#22036)

The numeric literal rule (#16973) also reads a changed comparison operator:
`return 0 <= n < 10` to `return 0 <= n <= 10`, in brackets, after `not` or as
the one argument of the builtin `bool`. Each strong related call must bind every
parameter the expression names to a literal. When both versions give the same
result for all of them the finding reads `weakly_exposed`; a call on the changed
edge (`f(10)`) keeps `exposed`. A returned `n < 10` stays a boundary finding when
a comment follows it.

## Module-Level Route-Client Amendment (#20397)

A test module that builds its client at module level
(`client = TestClient(app)`, the layout of FastAPI's documentation)
identifies the application the same way a client built in the test or in a
fixture does: the same pair of the client's application name and its import
is read against the route's decorator receiver, the factory and router
inclusion aliases included, so a client over another application stays a
rival. The reading applies only when all of the following hold:

- the statement is a top-level `NAME = TestClient(APP)` (or an annotated
  assignment) whose class is `TestClient` imported under that name from
  `fastapi.testclient` or `starlette.testclient`, or `AsyncClient` from
  `httpx` over an application, by an absolute import (a relative
  `from .fastapi.testclient import TestClient` is a package-local module);
- `NAME`, the class and `APP` (or its no-argument factory) are each bound
  once in the module, the class by a top-level `from` import and `APP` by the
  import the pair is read against;
- every other spelling of `NAME` in the file is `NAME.<request method>(`, so
  a second or conditional binding, `global` write, `del`, attribute write,
  parameter, local shadow, alias or argument refuses it;
- every other spelling of `APP` in the file is a client construction's
  argument or `APP.dependency_overrides`;
- the class is not spelled with an attribute (`TestClient.get = fake`);
- the module's bindings are enumerable (no star import or dynamic namespace
  writer such as `setattr` or `patch`) and no attribute named `NAME` or
  `APP` is assigned by the file or onto it by another workspace file;
- no replacement field of an f-string in the file names `NAME`, the class or
  `APP` (a field is code the spelling scan does not read);
- `APP`'s import is not repeated under a second name;
- no other workspace file imports the test module, at top level, inside a
  function or block, or by text (`import_module("...")`, `__import__`; a
  name that is not a literal counts as any module): such a file holds the
  client object and can change it without naming an attribute. A star import
  counts for its source module only;
- no fixture the test names as a parameter, and no autouse fixture in its
  module, its conftest chain or a module they import, may patch the client or
  the application (the route-client fixture rule of #19385), and every
  conftest on the chain was read.

The context-manager form (`with TestClient(app) as client:`) at module level
is not read, and a client imported from another module is not followed. A
write to the application made outside the test module and its fixtures (a
statement of a conftest or another module) is not seen, as for a client built
in the test body. A fixture reached only through `usefixtures` or through
another fixture's request is not read either, the same as for a
fixture-built client. The repository scan attaches no fixture definitions,
so it reads no module-level client.

Tests: `route_identity_tests.rs::a_module_level_client_identifies_the_application`,
`route_identity_tests.rs::a_replaceable_module_level_client_stays_unidentified`,
`route_identity_tests.rs::a_test_that_shadows_the_module_client_stays_unidentified`,
`route_identity_tests.rs::a_fixture_that_can_patch_the_module_client_withholds_it`,
`route_identity_tests.rs::a_module_level_client_does_not_widen_the_path_or_verb`,
`route_identity_tests.rs::a_fixture_body_does_not_borrow_the_test_modules_client`,
`route_identity_tests.rs::a_foreign_write_onto_the_test_module_withholds_its_client`,
`route_identity_tests.rs::a_module_client_another_file_imports_stays_unidentified`,
`route_identity_tests.rs::a_relative_import_of_the_client_class_stays_unidentified`
and
`repo_module_identity_tests.rs::given_module_level_route_client_when_repo_mode_then_not_exposed`.

## String Method Chain Amendment (#17798)

A strong exact-value assertion on an owner does not establish that a changed
string literal inside a chain of string methods affects that call.
`value = name.lower().replace("_", "-")` changed to `.replace("_", "+")`
returns the same text for every `name` without an underscore, so
`assert canonicalize("Foo") == "foo"` passes before and after the edit.

The Python adapter withholds `exposed` (the finding reads `weakly_exposed`)
when all of the following hold. This is the string twin of the changed numeric
literal rule (#16973) and uses the same gates.

- The changed line is `return <expr>` or `<name> = <expr>`, at the same
  indentation on both sides, and the old and new lines differ only in string
  literal tokens.
- `<expr>` is one owner parameter the body never rebinds, followed by one or
  more of `.lower()`, `.upper()`, `.strip()`, `.lstrip()`, `.rstrip()` with no
  argument and `.replace(old, new)` with two plain string literals and a
  non-empty `old`.
- Every string in the chain is an unprefixed literal whose decoded value is
  printable ASCII (an escape that decodes to printable ASCII, such as `"\x5f"`,
  is read as the text it decodes to). Every call input is printable ASCII with
  no escape and no prefix. On that text the modeled methods have one meaning.
- The owner is a function or method that does not call itself, every strong
  related call binds the parameter to such a string literal, and every way a
  test reaches the owner is a direct call the row reader enumerates.
- Both chains give the same text for every one of those inputs.
- The owner's module does not spell the owner's name followed by `(` anywhere
  but its `def` (a mention in a docstring or comment counts), so no helper of
  that module can re-enter the changed line with an input the rows do not
  show.
- Some string built from the strings the chains name (each searched string,
  its upper-case form, and the string padded with spaces or set between two
  letters) is transformed differently by the two versions. When a later step undoes the edit
  (`.replace("_", "-").replace("+", "-")` against
  `.replace("_", "+").replace("+", "-")`), no such string is found and the
  rule does not apply.
- Each chain has at most 32 steps, and the input and every intermediate text
  stay within 64 KiB. The size of a replacement is computed before it is
  built, so a chain of growing replacements is refused without building its
  result. A chain past either limit is not evaluated and keeps the previous
  verdict.

When every call runs the changed line, the missing discriminator names an
input the two chains transform differently, tried from the strings the chain
itself names (`"_"` in the example).

Any other shape keeps the existing oracle verdict: a keyword argument, a
`count` argument, another method, an f-string or concatenation, a non-ASCII
or escaped string, an argument the row reader cannot bind, or a test that
reaches the owner through a helper. One call whose input the chains transform
differently keeps `exposed`.

## Metrics

In addition to the cross-language metrics in RIPR-SPEC-0026, the Python
adapter contributes:

- `language_adapter_python_findings_preview`
- `language_adapter_python_owner_function`
- `language_adapter_python_owner_method`
- `language_adapter_python_owner_class_method`
- `language_adapter_python_owner_module_function`
- `language_adapter_python_oracle_exact_value`
- `language_adapter_python_oracle_error_path`
- `language_adapter_python_oracle_side_effect`
- `language_adapter_python_oracle_smoke`
- `language_adapter_python_oracle_broad_type`
- `language_adapter_python_canonical_gap_identity`
- `language_adapter_python_ripr_evidence_model`
- `language_adapter_python_missing_discriminator_boundary`
- `language_adapter_python_first_pr_start_here_path`
- `language_adapter_python_repair_class_predicate_boundary`
- `language_adapter_python_repair_class_return_value`
- `language_adapter_python_repair_class_exception_path`
- `language_adapter_python_repair_class_field_value`
- `language_adapter_python_repair_class_output_or_call_effect`
- `language_adapter_python_repair_guidance_suppressed_non_actionable`
- `language_adapter_python_repair_ranking_noise_control`
- `language_adapter_python_test_placement_verify`
- `language_adapter_python_repair_card_v1`
- `language_adapter_python_existing_test_strengthening`
- `language_adapter_python_route_decorator_repair_card`
- `language_adapter_python_agent_packet_v1`
- `language_adapter_python_swarm_queue_stale_packets`
- `language_adapter_python_gap_receipt_from_check_output`
- `language_adapter_python_real_repo_eval_receipt`
- `language_adapter_python_repair_routing_quality_metrics`
- `language_adapter_python_pilot_first_use_path`
- `language_adapter_python_pr_summary_repair_card_projection`
- `language_adapter_python_lsp_agent_packet_action`
- `language_adapter_python_lsp_repair_card_action`
- `language_adapter_python_lsp_pytest_skeleton_action`
- `language_adapter_python_static_limit_stop_reasons`
- `language_adapter_python_static_limit_dynamic_dispatch`
- `language_adapter_python_static_limit_decorator_indirection`
- `language_adapter_python_static_limit_missing_import_graph`
- `language_adapter_python_static_limit_metaprogramming`
- `language_adapter_python_static_limit_mocked_module`
- `language_adapter_python_static_limit_opaque_custom_assertion_helper`
- `language_adapter_python_static_limit_property_based_test`
- `language_adapter_python_static_limit_unresolved_pytest_fixture`
- `language_adapter_python_static_limit_unsupported_syntax`
- `language_adapter_python_static_limit_transitive_reach`

### Unresolved loop-comparison boundary (#12954)

For a changed adjacent relational comparison in the closed iterator and
accumulator selection shape (either `best = next(it)` followed by `for x in it`,
or `best = xs[0]` followed by `for x in xs[1:]` or `for x in xs`, both with conditional
`best = x` and `return best`), an unresolved boundary is
`infection_unknown` when each oracle-eligible test has one or more assertions
and each has a strong direct comparison of the owner call on a literal list
or tuple with a literal. A literal here is an integer, float, string or boolean
constant (numbers optionally signed); elements that compare equal under the
selector's `>=` or `<=` also compare equal under `==` against any such literal,
so the pin cannot tell which of two equal elements was selected. `None` and
container elements are not literals for this rule. The owner may have a second parameter unused by this
closed body, bound positionally, by name, or by an integer-literal default.
When there are two parameters, every default must be an integer literal even
when explicitly overridden, because defaults are evaluated at definition time. Such a scalar
does not resolve the loop's comparison operands. A
single line with multiple assertions or `and`
conjuncts qualifies only when every statement and conjunct is such a direct
pin. A test with exactly one direct owner-call assignment followed by one
literal equality assertion on that local also qualifies when test facts show
no implicit setup, substitution, opaque module or edited-test uncertainty.
Qualified calls must resolve to the owner through test imports. The changed
condition must be the comparison alone: a further `and` or `or` operand can run
on different iterations after the edit, so the selector is not closed. The one
exception is the `None`-seeded selector, `best = None` followed by
`for x in xs:` and `if best is None or x > best:`, whose guard has no effect and
only holds before the first element is taken; the guard is accepted only with
that seed and loop. An infinity seed, `best = float("-inf")` for `>`/`>=` or
`best = float("inf")` for `<`/`<=`, followed by `for x in xs:`, is read the
same way: it takes the first finite element under either operator. So is
`best = -math.inf` (`math.inf` for a minimum) when the module has exactly one
top-level `import math` and nothing else in it binds `math`, writes through it
or passes the module on. Another import of the module (`import math as m`),
a private attribute such as `math.__dict__`, a `"math"` string (a by-name lookup
such as `sys.modules["math"]`) or a star import also refuses the seed. So is
`best = -inf` (`inf` for a minimum) when the module has exactly one top-level
plain `from math import inf` and nothing else in it stores, deletes, binds or
defines the name `inf` (#12954 residual). A trailing `#` comment on any of
these recognised seed lines does not change the seed. The
result-alias form reads the test's own assignment; an earlier test's call
assigned to a local of the same name does not stand in for it. An assertion
that the owner call on an empty literal list or tuple `is None` (or `== None`)
may sit beside those pins in any of these tests: the empty input never enters
the loop, so it cannot observe the changed comparison. A `None` pin on a
non-empty input or an `is not None` check is outside the rule. The finding carries an infection stop
reason and no repair suggestion. Other source and test shapes retain their
existing behavior.

## Unconfirmed No-Path Wording Amendment (2026-12-08, #2379)

A `no_static_path` finding with no related Python test says what ripr could
not find, not that no test exists. The Missing line reads "ripr found no
Python test that references `owner(`; a test may still run it through a
caller, class or fixture ripr does not trace. Check the existing tests before
adding a pytest or unittest test that calls the changed owner." The triage
safe action names the same state ("ripr found no Python test that reaches this
code") and asks the user to check whether an existing test already runs the
code before adding one. Class, routing and the fail-closed repair card are
unchanged. Rationale: hosted mutation runs on real Python repositories killed
132 of 143 (cosmic-ray) and 1043 of 1219 (mutmut) mutants that ripr read as
having no discriminating test, so an instruction to add a test the user
usually already has was the wrong default.
For a dunder method the line names its class (`Box`) in place of
`__init__(`, which no test spells (#23374).

When the workspace holds no Python test at all, there is nothing to check
first (#20297). The Missing line then reads "ripr found no Python tests in the
analyzed workspace." and the Next step asks for a first test. This holds only
after a complete walk and read with no parse failure, when no file sits under a
test name or directory and no source names a test library; otherwise the
wording above stays. Class, confidence and routing are unchanged.

## Module-Level Table Reader Reach (2026-12-09, #16975)

An edit inside the one module-scope `NAME = <list, tuple, set or dict literal>`
statement (annotated or not) relates tests through the functions that read the
table. `NAME` must be bound once at module scope, with no `global`, walrus,
attribute write, star import or dynamic namespace writer. A reader is a unique
top-level function of the same file whose own scope loads the bare name `NAME`
and does not bind it (parameter, local, loop, `with`, `except`, comprehension
target) or nest a `def`, `class` or `lambda`. A test that calls a reader by the
direct-call rules, or calls a same-module caller of one through the bounded
helper-caller walk, relates as `helper_owner_call`: reach evidence only, never
an oracle. The finding is at most `weakly_exposed`; the name-proximity
abstention for `<module>` owners does not apply while such a row exists. Which
row a test input selects is not read, so an edit to a row no tested input
selects is reached, not credited, and exact-value credit stays with the
module-value evaluator. A reader may iterate the table or test membership (`for row in NAME`,
`x in NAME`) and may add rows (`NAME.insert`, `append`, `extend`); an alias,
`pop`, `remove`, `clear`, item store or other use of the bare name withdraws
the reach. A foreign file that rebinds, writes or names the table, any workspace
file whose code (not comments or strings) spells a name-writing reflective
construct (`getattr`, `setattr`, `exec`, `importlib`, ...), a test that
replaces a reader's code, and a reflective spelling in the table's own file
withdraw it too. A `sys.path` edit alone (a Sphinx `conf.py`) does not. A test
that calls a reader with a number, bool, `None` or container literal argument
is not followed, since the key it selects is not a string row key. Matching
the 2026-12 independent corpus, the reflective, bool-key and scalar-receiver
table fixtures keep `static_unknown`.
The reader link is a heuristic: it does not model package-init shadowing (an
`__init__` or sibling module that rebinds the name a reader resolves), so the
reach is a weak relation only. The table facts and reader scan are computed
once per file and table per run, shared by every changed row of that table.
A table no function reads, a reader no test reaches, a
shadowing reader, a rebound table and a method reader keep their earlier
result. Rationale: inflection's `PLURALS` row edit read `no_static_path` with
"no related test reaches this change" though `pluralize` is called by ten
tests and the mutant fails one.

## Three Everyday Test Shapes (2026-12-25, #21439, #21441)

Three common shapes notice an edit although their form looks weak:

- `assert f(x) is want` is an exact check when `want` is a `parametrize`
  argument whose every case is `True` or `False` (#21441);
- a member written over another at the same place (`("admin", "root")` ->
  `("admin", "owner")`) needs one call that passes either of the two (#21441);
- a dict literal of the same name in another module is that module's own
  table, unless the module imports the name, uses a star import or reads the
  name through another object (#21439).

## Module-Level Owner Stand-In Amendment (#21626)

A test module that imports the owner and then replaces the name for good at
module level (`def fee(*args, **kwargs): return 30` after
`from shop import fee`) hands every later call of that bare name to the
substitute. An assertion that spells the call already reads `orthogonal`
(#8247). The same holds when the assertion reads the call another way: a
local bound from it (`result = fee(10)`), a `pytest.raises` block around it,
or captured output after it. No assertion of such a test observes the
imported owner when the substitute is inert, so the finding is
`weakly_exposed`.

A name is replaced for good only when all of this is shown: every binding
of the name in the module is a top-level import, `def`, `class` or one-name
assignment; the last of them is a `def`, `class` or assignment written
after a `from ... import` of the name; that statement names the name only
as what it binds; no other top-level statement besides an import, `def`
or `class` names it; the replacement is inert; and the module assigns no
attribute of that name and spells it in no string. A replacement is inert
when its whole text (decorators, defaults, bases and body) spells no other
name the module binds and no run-time lookup (`globals`, `getattr`,
`__import__`, `eval` and their kin); a `Mock` or `MagicMock` imported from
`unittest.mock` is the one module name it may spell, and it holds no
`import` of its own and no name a `global` statement of the module binds. So a redefinition
before the import, a binding under `if` or `try`, a
`global` declaration, a `setup_module` that assigns the attribute back, and
a replacement that can run the owner (`fee = logged(fee)`, a saved copy, a
second import name such as `from shop import fee as real`, a helper, a
decorator, the owner's module or another production function) all keep the
existing reading.

Nothing else in the module may rewire the replacement. A `def` or lambda
whose defaults are plain literals keeps no state, so other code may call it;
any other use of the name (`fee.configure_mock(side_effect=core.fee)`,
`wire(fee)`), and any use at all of a class, a mock or a stand-in with a
mutable default outside the tests read below, keeps the existing reading. So
does a module whose setup or teardown functions, `pytest_*` functions, autouse
fixtures, decorated functions or running top-level statements spell a name the
module binds other than `pytest`, a plain mock and the replaced names, and one
that spells `usefixtures` or `pytest_plugins`. An autouse fixture, a hook or a
project import in a `conftest.py` above the test, or another file that assigns
the name on the test module, may put the owner back and keeps the reading too.

The test itself must be closed: every name its body reads is a replaced name
being called, a local the body binds, `pytest.raises` or `pytest.approx`,
`readouterr` of `capsys` or `capfd`, a plain builtin, a builtin exception or a
parameter whose own `pytest.mark.parametrize` rows spell no module name. Any
other parameter is a value from elsewhere whatever it is called, since `@pytest.mark.parametrize("value",
[core.fee(10)])` gives the test the owner's result; so are a module name, an
expression inside an f-string and a member of `self`, also one that shares the
name of a local. The test may carry only `pytest.mark` decorators that spell
no module name, and its class no base but `object` or `unittest.TestCase`. A
test that is not closed keeps its reading, and the same tests without the
module-level replacement keep `exposed`.

Known limits, kept as the existing reading: a stand-in whose docstring or
body names itself, and a module that lists the name in `__all__`, still read
`exposed`. A fixture that a plugin
installs around every test, or an autouse fixture a test module imports by
name, is not read and gets the stand-in reading.

## Imported Module Name Taken Again Amendment (#23225)

A test that calls the changed function through an import (`from pkg import
core`, then `core.limit(10)`) credits it only while the imported name still
holds the changed module, or an object of it, when the file has run. The name
is taken by a later assignment, `for`, `with`, `case`, `class`, `def` or
walrus, also inside a block, by an import from another module inside a block,
by `global core` in a function, by a write such as `globals()["core"] = ..`,
and by a star import of a workspace module that binds it. In
`pkg/__init__.py` the same statements take the name from the submodule, since
`from pkg import core` returns what the package holds. Bindings are followed
through at most six files. Of an `if` on a constant or on `TYPE_CHECKING`
(false when tests run) only the branch that runs counts. A `globals()` write
above the last import of the name does not take it.

An `except` branch counts when the `try` body may stop: an import in it, or in
a file it imports, names something the workspace does not hold, or that file
raises an error itself. A star import from a module whose `__all__` is not read
says nothing about the name.

A `try` that imports from a package the workspace does not hold, beside a
handler or an earlier line that gives the changed module, leaves open which of
the two runs, and so does any `if` whose condition is not a constant and that
has a path on which the name holds the changed module: the credit stays. The credit also stays
when the same module is bound again (`importlib.import_module("pkg.core")`,
`pkg.core`, `global core` with `from pkg import core`), and when a second file
could be the imported one (`core.py` and `tests/core.py`).

An assigned value takes the name only when it is known to be another object: a
constant or container, a name or member that leads to another file's object, or
a call of a class or function of the workspace. The body of that class or
function must import nothing, look nothing up by name (`getattr`,
`import_module`, `__getattr__`) and name nothing that leads to the changed
module. Any other value, such as a lazy loader or the result of an unread call,
leaves the question open and the credit stays.

The credit stays when the import of the changed module comes last, when the new
value is made from the name itself (`core = importlib.reload(core)`), when a
star import leads to no workspace module that binds the name, when the test
itself holds an import that names the module or the function, and when another import of the file brings the changed
function. When every import of the changed module has lost its name, no
assertion of the file is aligned with the change.

## Guarded Test Import Amendment (#23274)

A module-level block of a test file that holds only imports is read as those
imports, since a test that uses the name can only pass when they ran:

- `try` with `ImportError` or `ModuleNotFoundError` handlers that pass, give an
  imported name `None`, or import it from the same module under another
  absolute path (`from .pkg.core import limit` may find another file);
- `if` without `else`, unless its test is a constant or calls code of the
  project (`if limit(1) != 2:`);
- `with warnings.catch_warnings():` or `pytest.warns(..)`, also beside calls
  that set warning filters.

An `if TYPE_CHECKING:` block of imports does not run and is left out. A block
stays as written when it binds the name to anything else, may skip the file,
sets a flag such as `HAS_CORE = False`, or when the file asks whether the name
was imported (`skipif(core is None)`).

## Missing branch input guidance (#10705)

When every readable related call to a Python function skips a direct parameter-to-literal
equality guard around an edited exception message, the finding identifies the guard as the missing
input. For a returned numeric fallback such as `value or 20`, the finding
names a falsey input when all observed values are truthy. The explanation,
first missing discriminator and repair recommendation agree on the missed
input. The exception repair also retains its exception type and message check.

The diagnosis requires direct, enumerable calls. A call that enters the
branch, an unreadable argument or unresolved indirect reach withholds it.
Assertion strength and the suggested test location keep their existing rules.

## Conditional Definition Amendment (#20409)

A `def` or `class` nested in a module-level `if` or `try` (at any depth of
those two) is its own owner, as are the methods and nested functions it holds,
instead of falling to the `<module>` owner. Such a definition is graded like a
top-level one only while which definition runs is established:

- its name has exactly one module-scope binding, counted over the module
  without the arms a decided test never runs. Plain, augmented and annotated
  assignment, `del`, a second `def`, `class` or `import`, `for`, `with ... as`
  and `except ... as` targets, walrus, `global`, attribute writes, star
  imports, dynamic namespace writers and a module `__getattr__` all leave it
  unestablished;
- no method of the class is assigned as an attribute in the module;
- no other workspace file may rebind the name;
- it is not under an `if` that compares `__name__`.

A test is decided when it is a literal constant, `not` of a decided test, the
Python 2/3 version shapes above, or `typing.TYPE_CHECKING`, read by the same
closed recognizer as the type-checking-only blocks, so the `else` arm is the
one that runs. A definition chosen by a flag or version test is withdrawn when
another file may write `TYPE_CHECKING` or `version_info`, or the workspace holds
its own `typing` module. The workspace checks run in diff analysis; repo
evidence applies only the file's own checks. Definitions in
an arm a decided test never runs are not named; their lines keep the
`<module>` owner. Other version comparisons, platform tests and import
fallbacks are not decided: which interpreter runs the tests is unknown.

A sole definition under an undecided `if`, or in the body, a handler or the
`else` of a `try`, may not exist at all where the tests run. It earns `exposed`
only from a test that fails without its name. Such a test reads the name in
straight-line code: every statement is an assignment, expression, assertion or
import, or a `with` whose one context is `pytest.raises` or `assertRaises` for
a single built-in exception other than `Exception`, `BaseException`,
`NameError`, `AttributeError` and `ImportError` (and their subclasses). An
`if`, `try`, loop, `return`, other context manager or skip call refuses the
test, as does reading the name only where it may be left out (`hasattr(m, "f")
and m.f(3)`), through a parameter or a local of the same name, or when the name
is a built-in's.

What runs outside the body can end such a test as well: `setUp`, a fixture, a
`conftest.py`, a helper, or a skip at the top of the file. The rule is closed. A
test does not count when its module, a `conftest.py` above it, or a workspace
module those import, transitively, that names `pytest`, `unittest` or
`testtools`, uses a name that contains `skip`, `xfail` or `require`, or
`pytest_plugins`. Skip and `xfail` marks written as decorators, in `pytestmark`
or in a module-level name used as a decorator are left to the activation reader.
A test does not count either when it or its class has a decorator that is not a
mark, or when a `conftest.py` above it was not read.

Without such a test, an otherwise `exposed` finding reads
`static_unknown` and says that the definition may be missing. The calls that
leave such a definition relate no test to the functions it calls. A definition
in a `finally`, or under a constant test that holds, is graded like a top-level
one.

A top-level definition that a later `if` or `try` block may replace is also
unestablished. An unestablished owner's findings read `static_unknown` with the
`unsupported_syntax` limit naming the definition, with reach, observation and
discrimination unknown. The top-level definition keeps its calls, because it
still runs where the later block does not: a test that calls it is weakly
related to the functions it calls, as before this amendment. The calls of any
other unestablished owner relate no test to the functions it calls.

`with`, `for`, `while` and `match` blocks, and conditions inside a class body,
keep their previous owners.
