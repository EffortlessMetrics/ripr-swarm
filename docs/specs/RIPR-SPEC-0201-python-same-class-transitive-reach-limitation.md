# RIPR-SPEC-0201: Python same-class transitive-reach limitation

Status: proposed

Owner: product / swarm

Created: 2026-09-29

Linked issues:

- [#4765](https://github.com/EffortlessMetrics/ripr-swarm/issues/4765) —
  method owners reached only through other methods are a silent `no_static_path`.
- [#18171](https://github.com/EffortlessMetrics/ripr-swarm/issues/18171) —
  a function used as a value (dispatch dict, `functools.partial`, callback) by a
  reached function is a silent `no_static_path`.
- [#18332](https://github.com/EffortlessMetrics/ripr-swarm/issues/18332) —
  slice 2: relate the tests that call a same-class caller as `helper_owner_call`.
- [#18366](https://github.com/EffortlessMetrics/ripr-swarm/issues/18366) —
  raise the same-class caller relation depth from five to eight `self.` hops.
- [#17437](https://github.com/EffortlessMetrics/ripr-swarm/issues/17437) —
  a closure returned by its factory reads `no_static_path` with "add a test".
- [#18358](https://github.com/EffortlessMetrics/ripr-swarm/issues/18358) —
  relate methods reached through a same-class `getattr` name dispatch.

Linked PRs:

- None yet

Support-tier impact:

- No tier change. This spec adds an additive `static_limit_kind` value,
  `python_transitive_reach_unresolved`, on Python `no_static_path` findings
  where a test constructs or calls into the owner's class and a bounded
  same-class `self.` / `cls.` walk (depth ≤ 5) may reach the changed method.
  Classification stays `no_static_path` (fail-closed); no promotion to
  `weakly_exposed` or higher, and the witness is not a `related_tests` entry.
- No `schema_version` bump is required.
- Claim boundaries remain governed by the canonical ledger in
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`.
- Register `PythonTransitiveReachUnresolved` in `crates/ripr-contract/src/domain/language.rs`.
- No new crates, binaries, dependencies, parsers, runtime executors, or LSP
  servers introduced.

## Problem

A changed line inside a Python class method that tests reach only through the
object's public surface (another method, a protocol method such as
`__rich_console__`, or construction plus an internal `self.` path) is reported
`no_static_path` with 0 related tests and no limitation. The Rust adapter names
the analogous situation (`rust_transitive_reach_unresolved`, SPEC-0114). Python
says nothing, so the finding reads as "no test reaches this".

Slice 1 named the limitation only. Slice 2 (#18332, "Same-class caller
relation" below) relates the tests that call a same-class caller as
`helper_owner_call`; the limitation now attaches only where that relation
relates no test (a test that only constructs the class, a guard withholds the
relation, or the instance is built in a fixture or `setUp`).

## Behavior

### Trigger condition

After the Python classifier returns `ExposureClass::NoStaticPath` with empty
`related_tests` and no existing `static_limit_kind`:

1. The owner is a class `Method` or `ClassMethod`.
2. Another method on the same class has a bounded same-class path to the owner
   through `self.` / `cls.` calls, bound-method aliases (`fn = self.x` then
   `fn(`), or calls on a top-level local bound to the receiver's class
   (`cls = type(self)` or `cls = self.__class__`, then `cls.x(`; #17472),
   depth 1..=5. A local bound to the class of any other value is not an edge,
   and neither is one bound in a `@classmethod`, where `type(cls)` and
   `cls.__class__` are the metaclass.
   A method the class hands on as a value is an edge too (#21718):
   `loads(text, object_hook=self._revive)`, `super().__init__(self._check)`,
   `{"a": self._revive}`, `return self._revive`, or `hook = self._revive`
   passed on later. Something else may call it, and a `@property` read there
   runs. The positions are those of a function used as a value (#18171). A
   comparison, an unused read, an attribute of another object, and a receiver
   that the method, a `lambda` or a comprehension binds again are no edge.
3. A test import-provenances that class from the owner's module (full dotted
   module path, not a coincidental file stem) and either:
   - constructs it (`Class(` / alias / `module.Class(`), or
   - calls a class method that itself BFS-reaches the owner.

   The class names are the import-provenanced ones above plus those the
   direct-reach rule accepts, such as a submodule receiver (`from pkg import
   parser`, then `parser.Parser(`). A construction in a setup hook the test's
   framework runs counts as one in the test body: an attribute that the hook
   binds once to a construction of the class (`self.parser = Parser()` in a
   unittest `setUp`, the receivers of #9417) and that the test body does not
   rebind, whether or not the test then uses the attribute; a call of a
   class method on that attribute path is an entry call too (#18160). As in
   the body, the witness names the smallest entry name. pytest never runs
   `setUp` on a plain class, so it constructs nothing there.

Nested functions, lambdas, `@staticmethod` bodies, `super()`, and
non-receiver attributes are not edges. A `getattr` name dispatch is an edge only
for the slice 2 relation below, not for this limitation. A same-named class imported from another
module does not fire. A cross-module function façade that never constructs the
owner class does not fire.

### Enclosing-factory route (#17437)

When the same-class route finds no witness, a nested function owner gets the
same limitation through a function that encloses it, when:

1. The owner is a nested `Function` whose qualified parent is a `Function`,
   `Method` or `ClassMethod` owner in the same file that encloses it.
2. The enclosing body never calls it itself (`nested_called_by_parent` is
   false; a called nested function already relates through that call, #12141).
   Such a nested def runs only after it escapes: as the factory's return value
   (`make_safe(f)("0.1")`) or as a callback the enclosing body passes on
   (`re.sub(pattern, repl, text)`).
3. Some test reaches the enclosing function: it relates to it under the
   ordinary relation rules, or through the weak `helper_owner_call` caller
   relation, or, for a method, through the same-class route above. On the
   direct and caller relations, a test related only by name proximity (same
   file stem, a similar test name, a fixture name) only mentions the function
   and is not a witness; neither is a test that never runs (an unconditional
   skip; a `skipif` condition is not evaluated) or one whose activation is not
   established. For an enclosing method, a directly related test must also
   import the method's class in its own file. The same-class route keeps its
   own witness rules, unchanged here.

When the enclosing function has no such test and is itself a nested `Function`
its own enclosing body never calls (a decorator's `wrapper` inside `decorator`
inside the factory), rule 3 is tried on the next enclosing function, at most
four functions up. A nested function with no reached enclosing function stays a
plain `no_static_path`.

The witness names the function the test reaches as the entry, the first
unresolved edge reads `a function value the enclosing function may return or
pass on`, and the analyzer route is
`analysis/python-enclosing-factory-reach`. The class stays `no_static_path` and
the witness is not a related test. The missing line and the Static limitation
block name the cause (a test may run the nested function through a value its
enclosing function returns or passes on as a callback, which ripr does not
trace) and the next step: check the tests that reach the enclosing function
first; for a returned function,
call it and assert on that call's result or the exception it raises; for a
callback, assert on the enclosing function's result. The rule does not check
that the nested function escapes: one that is never used gets the same line,
which withdraws the "add a test" advice and grants nothing.

Since slice 2, a test that calls a class method reaching the owner is usually
related through `helper_owner_call` first, so that entry call names the
limitation only when that relation is withheld (see "Same-class caller
relation").

### When found

Set `Finding.static_limit_kind = Some(StaticLimitKind::PythonTransitiveReachUnresolved)`.
Push `StopReason::TransitiveReachUnresolved`.
Push an honest "may" limitation message, a witness pointer, and the four
structured evidence prefixes (`limitation_last_established_edge`,
`limitation_first_unresolved_edge`, `limitation_analyzer_route`,
`limitation_non_claim`).

Replace any "ripr found no Python test that references" missing line so the finding does not
claim that no tests exist.

The classification **stays `no_static_path`**. The witness is **not** added to
`related_tests`. This is a named limitation, not a reach or coverage claim.

### Value-reference trigger (#18171)

The same limitation also attaches when the owner is a unique top-level function
of its file (not rebound at module level) and a function or method of the same
file lets the owner's name escape as a value, not as a call callee. The
escaping positions are: a call argument or keyword value (`partial(fn, 1)`,
`register(fn)`); an element of a dict (value), list, tuple or set literal or
a comprehension element; a `return`, `yield` or `lambda` body value, also
through a conditional or `or`/`and`; the subscripted base of a read or the base
of `.get`/`.items`/`.values` (a module-level table such as
`CONVERTERS = {"pct": percentage}` that the function loads); and the right-hand
side of `alias = name` when the scope then calls `alias` or lets it escape (read
without order, so it over-approximates). A comparison or `is` operand, an
attribute base (`name.__name__`), an arithmetic operand, an unused assignment
and a name bound by a `lambda` or comprehension parameter inside it are not
escapes.

A loop or comprehension that iterates a module table also lets its entries
escape (#19110). The first iterable in a comprehension resolves in the outer
scope. Later iterables and the body see the comprehension's bindings. Storing
a value into an attribute or subscript, selecting a conditional callee and
supplying a parameter default also count. Defaults resolve in the defining
scope, before the function binds its own parameters. A call or escaping use
can refer to a chain of simple aliases, including an assignment expression.
Each alias is followed at most once. Shadowed uses leave outer aliases unused.
For this disclosure, `setattr(obj, "field", callback)` counts as an attribute
store when the written field is known and the callback remains uniquely bound.
A dynamic field or another opaque namespace writer keeps the binding unresolved.
The ordinary credit checks continue to treat `setattr` as a dynamic writer.

The referrer must be reached by a test: the test relates to the referrer
directly, reaches it through the weak caller relation (`helper_owner_call`), or
the referrer is a method that satisfies the same-class trigger above. A method
referrer is also reached when a test relates through a caller outside the class
to another method of the class whose `self.` calls reach the referrer: `parse`
returns `Parser().run(x)`, and `run` calls `self.inner(x)`, which holds the
owner (#21667).

The reference is read from the parse of the referrer's own scope: a comment, a
string, an attribute (`obj.percentage`), a parameter, a name the referrer binds
and a nested definition's block are not references. A direct call of the owner
is not a value reference (it is the weak `helper_owner_call` relation, #4568).
The evidence uses analyzer route `analysis/python-value-reference-reach`, names
the referrer as the first unresolved edge, and the missing line says a test may
reach a function that holds the owner as a value. Classification stays
`no_static_path`, `related_tests` stays empty and no credit is given: the
callable that runs the owner is not traced, and nothing shows the test's
assertion observes the owner's result.

### Code that leads from a test to the owner (#21456)

In a diff run, an owner that no test and no followed caller relates to, and for
which the same-class and enclosing-function triggers name no witness, is looked
up the other way round. ripr walks back from the owner over every top-level
definition that names it, or names a definition found before: a function, a
class, a table, a statement that fills one (`TABLE.update(..)`). The walk goes
through imports, star imports, module objects (read by attribute, or handed on
as a value) and pytest fixtures, which are asked for by parameter name. A
method starts from its class, and is followed where the class and the method
are both named or where the class calls it on `self`; a dunder method follows
its class; a nested function starts from the function around it.

A test file counts when a test in it that may run uses the place, or something
that runs beside its tests does: a module-level statement, a fixture, or a
function the runner calls by name such as `setUp`. A helper without decorators
is followed to the test that calls it. A test class also has the methods of a
base class in another file, so their `setUp`, or a helper a test calls on
`self`, counts as its own. A fixture counts for the tests it serves that take
it, that name it in `usefixtures`, or for all of them when it is `autouse` in
their file or a `conftest.py`.

When the walk arrives at a test file with an assertion, the finding is
`static_unknown` with the limit `python_transitive_reach_unresolved`. It names
that test file and what the file uses:

> No test calls `dot` directly, but `tests/test_flat.py` uses `flatten`, whose
> code leads to it. ripr cannot tell whether that test would notice this change.

What it names stands in the test file, or is what the runner runs for its tests:
a file that only hands the module on uses `app.show`, not the function inside
it, a fixture goes by the name a test asks for, and an inherited method by the
test class.

This relates no test, gives no credit and offers no repair: nothing shows that
the call runs. The value-reference trigger above keeps `no_static_path` where
this walk finds no test. The walk does not arrive

- through a name that a parameter or a local binding hides;
- through a subclass that replaces the method, or a method of that class on the
  way to it, without calling it on `super()`;
- at a test file that patches a name on the way;
- through an attribute of something else: `demo.dot` and `d.get("dot")` are not
  the same `dot`, and `subprocess.run` is not `Tool.run`;
- through an import inside another function;
- at a test that never runs, or a helper that no test calls;
- through a fixture that the test's file, its class or a nearer `conftest.py`
  replaces, or that `parametrize` supplies the parameter for;
- to a method called on an object from a call, a fixture or a factory, where the
  class is not named beside the call, unless the reading below finds both
  apart;
- for module-level code, which has no name to follow.

It still arrives at a test file through a few uses that may not run: a helper
with a decorator, a helper method of a test class, a fixture no test takes, and
the `setUp` of a skipped class that has a base class of the project.

### A class named in one place, its method called in another (#21884)

`def parse(): return Result()` names the class and not the method;
`parse().search("dot")` in the test, or `for step in self.steps:
step.process(text)` in tested code, names the method and not the class. So the
walk above stops at a method: at the owner when it is one, or at a method
whose code leads to the owner (`Result.search` reads the table that holds
`dot`). Where the walk finds no test, ripr reads up to 8 of the methods it
passed, nearest first, in two parts: the test files that the walk reaches from
the method's class alone, and the calls of the method's name on some object
(`x.search(..)`, not `self.search(..)`, and not an attribute of an imported
module). The finding is `static_unknown` with
`python_transitive_reach_unresolved` when one of those test files has such a
call in a test that may run or in its other code, or the walk reaches it from
a definition outside the test files that has one:

> No test calls `dot` directly, but the code of `Result.search` leads to it,
> and `tests/test_core.py` uses `parse`, whose code leads to class `Result`,
> and `tests/test_core.py` calls a method named `search` on some object. ripr
> cannot tell whether that object is an instance of `Result`, or whether that
> test would notice this change.

Nothing ties the object to the class, so this is weaker than the reading
above: it relates no test, gives no credit and offers no repair. Code that
tests never run reads the same way when the class is made by tested code and
the method's name is called on anything there, which costs that code its
`no_static_path`. It keeps `no_static_path`:

- when no tested code names the class, or names it only to say a type (a
  return or variable annotation, what `isinstance` checks against);
- when the only code that names it names a subclass that defines the method,
  or another method the object runs on the way to the owner, again;
- when the name is called only in another test file, in a test that never
  runs or in code no test reaches, or is only read (`args.search`) and never
  called, which also leaves a property out;
- when the test file that would count, or a `conftest.py` above it, mentions
  a patch or a mock and also quotes a name on the way from the method to the
  changed function (both included), or mentions a name strictly between
  them: nothing ties the test to that way, so any such mention counts;
- when the changed function is a dunder method, which keeps the limit that
  names how Python runs it;
- when no test file calls the name itself and more than 24 definitions outside
  the tests do.

Every changed function behind the same method gets the same answer, up to
the bounds of one run: past them the finding stays as it was. A dunder
method follows its class as before.

### A method run through `getattr(self, name)` (#23809)

`func = getattr(self, "_process_" + kind)` then `func(item)` names none of
the methods it may run. Where the walk above finds no test for a changed
method, it is asked once more with one reading added: a call of what
`getattr(self, name)` or `getattr(cls, name)` gives, with a name that is not a
string literal, is a possible use of every method of the class that is not a
dunder, and of what those call. The call is `getattr(self, name)(..)` or a
call of a local that the same function assigns from such a lookup, with or
without a type written on the assignment (`run: Handler = getattr(..)`); a lookup
whose result is returned, stored or passed on (a data attribute read by name)
counts for nothing, and so does a lookup by a string literal (left as it
was).
Where the name has a written start or end around one slot
(`"_on_" + kind`, `"visit_%s" % kind`, as in "Name dispatch" below), only the
methods whose names have them may be run; `_check_dot` is not behind
`getattr(self, "_token_led_%s" % kind)(..)`.
The slot may be empty (`"render" + suffix` runs `render`), a part that
holds a second slot is not written text, and a `__name` method is ruled out
only by a start that does not begin with `_`.

So a method run that way, and what it calls, reads as the method holding the
lookup does: `static_unknown` with `python_transitive_reach_unresolved` where
tested code leads to that method, and `no_static_path` where none does. The
finding says the way there runs through such a lookup and that ripr cannot
tell whether it ever runs the changed method. The lookup counts where it
stands in the method's own class or in a class that extends it; a lookup in a
base class does not reach the methods a subclass adds, and one on another
object (`getattr(other, name)`) reaches none. As above, no test is related
and no credit follows.

The second reading has its own bounds, the count of files it may read among
them, and remembers its own dead ends, and is
asked only where the first finds nothing, so a finding the first reading
settles is the same with or without lookups in the workspace. It answers
only where the way from the test to the changed method has a step that such a
lookup alone makes; a way without one, which the first reading stopped short
of at a bound, keeps `no_static_path`. Where it reads a method apart from its
class (#21884), it takes the eight nearest methods behind a lookup among the
64 nearest passed, so the helpers of a looked-up method are not crowded out by
nearer methods the first reading already answered for. It is skipped where no file spells
`getattr(`.

Known limits: `self` is read by name, so a nested function, a lambda or a
`@staticmethod` with a parameter of that name, or a method that rebinds it,
counts as the object; a local is matched by name anywhere in the function.
Both only turn `no_static_path` into "cannot tell".

### When not found

Leave the finding exactly as the direct-call classifier produced it.

### Same-class caller relation (slice 2, #18332)

Before the limitation is considered, a method owner relates through the
same-class methods that call it, the way a module helper relates through the
functions that call it (#4568) and a method reached from a protocol dunder
relates through that dunder (#13776, example 7):

1. The owner is a `Method` or `ClassMethod`, not a dunder, its name is defined
   exactly once in its class body, and no class of the owner's file that may
   descend from the owner's class defines a method of that name. A class
   whose bases lead only to imported, builtin or unrelated classes of the file
   does not descend from it, such as `AsyncClient` beside `Client` (#21250); an
   unreadable base may (a subclass there may override the method the
   `self.` call dispatches to).
2. A caller is a method of the same file and class whose `same_class_callees`
   path reaches the owner within eight hops (the edges of the trigger
   condition: `self.` / `cls.` calls and bound-method aliases, plus the name
   dispatch of "Name dispatch" below; no `super()`, nested function, lambda or
   `@staticmethod` edges).
   `__init_subclass__` and `__del__` are never callers; `__init__` is. A
   method name defined more than once in the class body is no hop (the last
   definition binds it, and the extractor does not tell which one that is),
   so an earlier definition's edge never stands for a later one (#18375).
   When every base of the class can be read, the methods its instances
   inherit from classes of the same file are callers too, and a
   `super().name()` call is an edge (`Option(...)` runs
   `Parameter.__init__`, which calls `Option._parse_decls`, #21252). A name
   that two of those bases define is no hop. The test must build or call the
   owner's own class, as in item 3.

   When none of this relates a test, two more readings are asked (#22647).
   The first asks the same for each class of the file that descends from the
   owner's class and inherits the method: `String(...)` runs `Field.__init__`,
   which calls `Field._normalize`. The second takes a test that uses a
   top-level function or class of the file whose code may build the owner's
   class or such a subclass (`@lru_cache`), makes a check, and calls a method
   by the name of one that leads to the owner (`.cache_info()`), unless
   building the object already runs it. It does not read which object that
   call is made on. Both are reach only, and a test that may replace a method
   on the way relates through neither.
3. A test relates when its own relation to a caller is oracle-eligible: it
   calls the caller on a receiver bound to the class (`Parser().parse(...)`),
   or constructs the class for `__init__` (`constructor_call`). For a caller
   that is not a dunder, the call itself must be on such a receiver: the class
   imported from the owner's module called through (`Parser.parse(`),
   constructed inline (`Parser(...).parse(`), bound to a local (`p =
   Parser(...)` then `p.parse(`), or a setup-hook or literal fixture instance
   of the class. A separate reference to the class beside `Other().parse()`
   relates nothing (#18375). The calls are read from the parsed body, so
   `Parser(...)` and `.parse(` on separate lines are one call. Every binding
   of a local receiver in the body must be a construction of the class. Any
   other one withholds the relation, because the call may then run on another
   object: a test parameter, a walrus, `for`, comprehension, `with`, tuple or
   `except` target, an import, a `case` capture, a `global` declaration, or a
   nested `def`, `class` or parameter of that name (#18332). `with
   Parser(...) as p` counts among them, because `__enter__` may return
   another object. The reading does
   not follow order or scope, so a name reused in an unrelated comprehension
   withholds it too. The nearest
   caller the test relates to is named in the `helper_owner_call: <caller>
   calls ...` evidence line.

4. The test body names the owner's class through an import of the owner's
   module, names no other workspace class that defines a method of the
   owner's name (a subclass or namesake whose method may run instead), and
   does not replace that name (a patch helper, `setattr`/`delattr`,
   `obj.name` as the target of a plain, annotated, augmented, tuple, `for`,
   `with` or `del` statement, or its own `def name(` in the body; a body that
   does not parse counts as replacing it; any patch decorator on the test
   withholds it too). The same filter applies to a
   method owner reached from a protocol dunder (example 7), so a test that
   patches the owner no longer relates through the dunder.
5. Row order (#18345): helper rows (`helper_owner_call`, and the module and
   route helper rows that share the list) whose test body names an
   attribute the changed line reads through `self.` / `cls.` (with or without
   its leading underscores, so `self._max_table_width` matches a test that
   sets `max_table_width`; a method call such as `self._clamp(` is not an
   attribute read) are listed first, each group keeping its earlier order.
   The match is textual: the test body mentions the name, whether it sets it
   or not. A plain or annotated assignment target (`self.output` in
   `self.output = self.limit`) is a store, not a read; an augmented target
   (`self.count += 1`) reads. A changed line that only stores names no
   attribute and leaves the order as it was. A changed line that is a piece
   of a longer statement (its code ends with `,` outside its own brackets, or
   it closes a bracket it did not open, as in the keyword line
   `width=self.width,` of a call) or that starts with `return`, `yield`,
   `assert` or `raise` stores nothing, so all its attributes read. The keyword-argument preference
   (#15292) applies inside each group and never moves a helper row that names
   no such attribute ahead of one that does (#18375). No row gains or loses a
   relation or an oracle. Consumers that take the first
   related row see this order: a decorator-control static limit (`skip`,
   `xfail`, an unresolved `pytest.param` id) names the first such test in it.
   A later credit-ranked sort (module-value, module-constant or bool credit)
   may reorder the rows again.

#### Name dispatch (#18358)

A method that looks a method up by a built name and calls it
(`led = getattr(self, "_token_led_%s" % kind)` then `led(left)`) is an edge to
every method of its class that the name can spell. All of these hold:

- the call is `getattr(<receiver>, <name>)` or
  `getattr(<receiver>, <name>, <default>)` on the method's own receiver (or a
  local bound to its class);
- `<name>` is `"pre%ssuf" % x`, `"pre" + x`, `f"pre{x}suf"` (no conversion or
  format spec) or `"pre{}suf".format(x)`, with exactly one slot, a non-empty
  literal prefix, and at least two ASCII letters or digits in prefix and
  suffix together (`do_`, `on_`; #21643). `<name>` may also be a local the
  method binds exactly once, by a plain assignment written above the lookup,
  to such an expression (`name = "visit_" + kind`); a parameter, a walrus
  target, a comprehension target, a name bound a second time anywhere in the
  method, or an assignment inside a nested function or class is not read;
- the result is called, directly or through a local of the method body; a
  lookup that only tests for the method, returns it or passes it on is no edge.
  The local is the one binding of its name in the method, with three written
  fallbacks to a method of the same receiver read beside it (#21643): the
  lookup at the top level of the method followed by `if led is None:` or
  `if not led:` whose body assigns `led = self.method`; the lookup as a
  statement of a top-level `try` whose handlers assign `led = self.method`;
  and `led = getattr(self, .., None) or self.method`, read in written order
  up to the first operand that always binds (any `self.name`, or a lookup
  whose default is not the literal `None`), and not at all when another kind of operand is present.
  Any other binding of the local, anywhere in the method, keeps the lookup
  unread;
- `getattr` is the builtin: the module does not bind or assign the name and
  writes no namespace dynamically (`setattr`, `globals`, `patch` and the rest
  of the module-binding reading), and the method has no parameter or local of
  that name. A write on a method's own object is set aside before that
  reading (#21643): `setattr(self, ..)`, `delattr(self, ..)`,
  `self.__dict__`, `vars(self)` and `locals()`, written in the own
  statements of an undecorated method of a class, where `self` is its first
  parameter and nothing in the method binds that name again (a `nonlocal`
  declaration included). The module must not bind `setattr`, `delattr`,
  `vars` or `locals` at any depth, replace a whole `__dict__`
  (`x.__dict__ = ..`; a write into one, `self.__dict__[key] = value`, is
  fine), spell `getattr` as data, or name `builtins`, `__builtins__`,
  `__import__`, `import_module`, `modules` or `__self__`. Those names are
  the plain ways to hold a module as a value, since a method can be handed
  one in place of an instance; a module reached another way (through
  another file's attribute, say) with a computed name is not seen.
  Any other dynamic
  write in the file (on another object, in a module function, a nested
  function or a decorated method, `globals()`, `sys.modules`) keeps every
  dispatch in the file unread;
- no `__getattribute__` is defined in the owner's file.

A method name fits when it starts with the prefix, ends with the suffix, is
longer than both together and does not start with `__` (Python mangles those).
A bound-method default (`self._error_nud_token`) of such a call is an edge too.
The other guards of this relation are unchanged, so a subclass override in the
file, a test that replaces the method and a test that does not call an entry
method on the class still relate nothing. Which values the slot takes at run
time is not read: a fitting method that no input selects is still related,
which is why the reading stays weak. A dispatch table, a lookup bound by a
walrus (`if (led := getattr(..)) is not None:`) and a lookup inside a nested
function or lambda are not read.

Known limits: the edge list over-approximates (a recorded `self.` call under a
dead branch or after a `return` still counts); the class reference is read
from the test body only, so a test that builds the instance in a pytest
fixture or a unittest `setUp` relates nothing through this route, and a
subclass defined at module level of the test file is not seen.

A module helper that such a dunder calls (`fquotmod` from `Duration.__add__`)
also relates when the operands come from a parametrize table: for each operand
that is an argname, some row pytest runs builds an object of the class, inline or
in a module list (`left + right` with `(Duration(3), Duration(4))`, #21231). An
argname the rows give only plain values (`right` in `(Duration(3), 5)`), one the
body rebinds, or one `indirect=` routes to a fixture does not count.

The relation is `helper_owner_call`: reach only, never an oracle, so the finding
reads `static_unknown` with a limit that names the callers (#21313), never
`exposed`, and the limitation below does not attach because a test is
related. A test that only constructs the class still relates nothing when
`__init__` does not reach the owner (example 1 keeps the limitation).

Measured on real mutmut outcomes in #18332: killed mutants in parse and
jmespath.py moved from `no_static_path` to `weakly_exposed`, and surviving ones
moved with them, so the reading is no evidence either way (#21313).

## Reach through other code of a test file (#23080)

When no relation finds a test for a changed top-level function, ripr reads the
test files that import it and name it, and follows names from the function over
the definitions of the file: functions, methods, and names assigned at the top
of the file or of a class. The finding reads `static_unknown` with the limit
`python_transitive_reach_unresolved`, and names the file and the definition,
when a test that is not skipped

- reads such a definition, on `self` also one of a base class or subclass in
  the file, or takes it as a fixture; or
- has one run around it: `setUp` and the like of its class or a base class,
  `setup_module`, a fixture with `autouse` that is not `False`; and
- asserts something, itself or in a definition on the way.

A test directory's module without tests (`tests/helpers.py`) counts for the
test files that import the leading function from it, one import deep, and there
too something on the way must assert. No test is related and nothing is
credited.

The walk goes by name, not by object: an attribute of another object with the
name of a definition that leads there (`Fake().run`, `Shop().price`) counts as a
use of it, and so does a method that a subclass replaces. A name that
`parametrize` fills from its table is that value, not the fixture or function of
the file, unless it is `indirect`.

A file is passed over when it quotes the name after a quote, a dot or a colon
(`patch("p.m.price")`, `setattr(m, "price", fake)`) or assigns it on an object:
its tests may run a stand-in. Not followed, so the finding keeps `no_static_path`:
a changed method or class, code in a top-level `if` or `try`, and a base class
in another file.

## Required Evidence

- Positive fixture: `fixtures/python_transitive_reach_positive/` — limitation fires.
- Negative fixture: `fixtures/python_transitive_reach_negative/` — limitation does not fire
  for a same-named other-module class.
- Name-dispatch fixture: `fixtures/python_getattr_name_dispatch_reach/` — a
  called lookup relates weakly, a lookup that only tests for the method does not.
- Unit tests in `crates/ripr/src/analysis/language/python/transitive_reach.rs`
  covering construction, alias/module import, bound-method alias, classmethod
  `cls.` edges, import-without-construct, other-module class, missing self-path,
  getattr/foreign receiver, nested function, lambda, same-class depth 8 vs 9,
  transitive-reach depth 5 vs 6, direct
  `.owner(` remaining related, and a `requests.post`-style façade staying silent.

## Non-Goals

- Relating a test that only constructs the class or only references it; the
  slice 2 relation needs the test to relate to a caller (#18332).
- Tracing dunder protocol dispatch (`console.print(table)` → `__rich_console__`)
  except insofar as constructing the class plus an internal `self.` path is
  enough to *name* the limitation. The one exception is a syntactically
  exercised protocol dunder of the helper's own class (example 7, #13776),
  which stays `static_unknown` and earns no relation or credit.
- Function-to-helper and cross-module façade reach (#4568).
- Seeing a route method replaced outside the test body (a helper the test
  calls, or an autouse fixture) or through an indirect class reference
  (`type(obj)`, `obj.__class__`, an alias of the class). Inside the body, any
  patch writer aimed at the owner's class by name, bare or module-qualified,
  withholds the slice 2 relation, whatever name it replaces (#18946 review).
- Promoting classification, emitting a repair packet, or claiming coverage.

## Acceptance Examples

The limitation applies only where no credit already relates a test. A chain of
one-`return` callables that a test pins exactly is evaluated instead
(RIPR-SPEC-0028, #9226), so examples 1, 5 and 6 credit `exposed` when every hop
is in that model and the pinned assertion flips with the edit. Otherwise they
read as written below.

1. `table = Table()` and `render` → `_get_padding_width` via `self.`: `no_static_path` + `python_transitive_reach_unresolved`.
2. `from other.models import Table; Table()`: silent `no_static_path`.
3. `from src.table import Table` with no construct/call: silent `no_static_path`.
4. `table._get_padding_width(` in the test: related test; this limitation does not attach.
5. `requests.post(...)` without constructing `PreparedRequest`: `static_unknown` in a diff run, naming the test file (#4568, #21456).
6. nine-hop `self.` chain beyond the slice 2 caller bound: `static_unknown` in a diff run, naming the test file (#21456).
6a. `self.parser = Parser()` in a unittest `setUp` (or `from pkg import
    parser`, then `parser.Parser()`) and `self.parser.parse(...)` in the test,
    with `parse` → `_do_parse` → `_parse` via `self.`: `no_static_path` +
    `python_transitive_reach_unresolved` (jmespath, #18160). The same hook on
    a plain pytest class, a same-named class from another module, or an
    attribute the test body rebinds stays silent.
7. A non-dunder helper that only a same-class dunder reaches through `self.`
   (`Cache.getsizeof` via `Cache.__setitem__`, `LFUCache.__touch` via
   `LFUCache.__getitem__`; #13776) and a test that references the class through
   an import of the owner's module and uses the protocol syntax of one of those
   dunders somewhere in its body (`cache[key] = value`, `len(cache)`, `with
   cache:`, `a == b`, ...). The syntax is not tied to an instance of the
   owner's class (a dict subscript in the same test counts); that is accepted
   because the reading only withdraws the confident claim and grants nothing:
   the finding reads `static_unknown` with `dynamic_dispatch` (or
   with `python_transitive_reach_unresolved` when the explicit dunder call
   relates the test), never
   `exposed`, and no oracle credit. A test that only constructs the class (as
   in examples 1 and 2), imports a same-named class from another module, or
   exercises no protocol of a reaching dunder stays `no_static_path`; a dunder
   with no syntactic protocol (`__rich_console__`, `__repr__`, `__call__`)
   never satisfies the rule, constructor and finalizer dunders (`__init__`,
   `__new__`, `__post_init__`, `__init_subclass__`, `__del__`) never start the
   protocol reach (a helper `__init__` reaches relates only through the
   same-class caller relation when a test constructs the class, #18332),
   and dunders never reach another class's helper (name mangling keys the
   helper to its own class).
8. Whenever the implicit-dunder `dynamic_dispatch` limit attaches (a dunder
   owner, or a helper reached from one as in example 7) and no test relates,
   the reach stage reads `unknown`, not `no`, and its summary says the owner
   may be reached through dunder syntax and that test reach is not
   established; it never names "0 related" tests beside a limit that
   withholds that claim (#15339). An untested owner with no such limit keeps
   reach `no` with "0 related". The class stays `static_unknown`, and the
   stage never reads `yes` from this rule.
9. `Parser('a').parse('x, y')` in a test, `parse` -> `self._split` ->
   `self._strip`: a change in `_split` or `_strip` reads `static_unknown` with
   the test related as `helper_owner_call` through `Parser.parse`, no oracle
   (#18332). A helper `__init__` reaches relates a test that constructs the
   class through `Parser.__init__`. A same-file subclass overriding the helper,
   a same-named class from another module, a call only inside a nested
   function, and a nine-hop chain relate nothing. A called
   `getattr(self, "_parse_" + kind)` dispatch in `parse` relates the test to a
   change in `_parse_int`; `getattr(self, kind)` relates nothing (#18358).

## Test Mapping

- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::partial_argument_of_a_reached_function_names_limitation`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::dispatch_table_read_by_a_reached_function_names_limitation`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::value_reference_in_an_unreached_function_stays_silent`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::table_no_reached_function_reads_stays_silent`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::local_binding_or_parameter_shadowing_the_name_stays_silent`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::attribute_comment_and_string_mentions_stay_silent`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::a_method_reached_through_an_object_built_in_place_names_the_value_reference`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::a_method_the_built_objects_call_does_not_reach_stays_silent`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::a_direct_call_is_not_a_value_reference`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::same_named_function_in_another_module_is_not_the_owner`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::a_method_handed_on_as_a_value_names_limitation`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::an_attribute_that_hands_no_method_on_stays_silent`

- `crates/ripr/src/analysis/language/python/transitive_reach.rs`
- `crates/ripr/src/analysis/language/python/dunder_helper_reach_tests.rs`
- `crates/ripr/src/analysis/language/python/same_class_caller_reach_tests.rs`
- `crates/ripr/src/analysis/language/python/tests.rs::unbound_dunder_reach_stage_is_unknown_while_ordinary_untested_owner_stays_no`
- `fixtures/python_dunder_truthiness_foreign_import/`
- `crates/ripr-contract/src/domain/language/tests.rs::static_limit_kind_wire_strings_are_stable`
- `fixtures/python_transitive_reach_positive/`
- `fixtures/python_transitive_reach_negative/`
- `fixtures/python_public_method_helper_reach/` (same-class caller relation and row order)
- `crates/ripr/src/analysis/language/python/classify/tests.rs::self_attribute_names_reads_self_and_cls_attributes_only`

## Implementation Mapping

| Component | Location |
|---|---|
| `StaticLimitKind::PythonTransitiveReachUnresolved` | `crates/ripr-contract/src/domain/language.rs` |
| Same-class callee facts | `crates/ripr/src/analysis/language/python/same_class_callees.rs` |
| BFS + post-classify attach | `crates/ripr/src/analysis/language/python/transitive_reach.rs` |
| Same-class caller relation (slice 2) | `crates/ripr/src/analysis/language/python/related_tests/same_class_callers.rs` |
| Classifier wiring | `crates/ripr/src/analysis/language/python/classify.rs` |
| Stop-reason map | `crates/ripr/src/analysis/language/python.rs` |

## Metrics

- Gate: 0 golden drift on existing fixtures; both new transitive-reach fixtures passing.
- Behavioral repro: positive fixture shows `static_limit_kind: "python_transitive_reach_unresolved"`,
  classification stays `no_static_path`, `related_tests` empty. Negative fixture shows
  bare `no_static_path` with no `static_limit_kind`.
- Unit tests in `crates/ripr/src/analysis/language/python/transitive_reach.rs` cover
  construction, alias/module import, bound-method alias, classmethod, import-without-use,
  other-module class, missing self-path, getattr/foreign receiver, nested function, lambda,
  transitive-reach depth 5 vs 6, same-class caller depth 8 vs 9, direct owner
  call, and a cross-module façade staying silent.

## Follow-up Boundary

Slice 2 (#18332) relates method-to-method tests as `helper_owner_call`.
A `getattr` whose name has no literal part, a name built in a local before the
lookup, a base-class visitor whose handlers live in a subclass, and functions
passed as values (#18171) remain unrelated.
