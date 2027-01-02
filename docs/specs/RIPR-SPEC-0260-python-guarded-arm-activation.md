# RIPR-SPEC-0260: Python guarded-arm activation gate for return-value credit

Status: proposed

Owner: product-analysis

Created: 2026-10-14

Linked issues: [#7392](https://github.com/EffortlessMetrics/ripr-swarm/issues/7392),
[#9002](https://github.com/EffortlessMetrics/ripr-swarm/issues/9002),
[#9184](https://github.com/EffortlessMetrics/ripr-swarm/issues/9184),
[#9429](https://github.com/EffortlessMetrics/ripr-swarm/issues/9429),
[#13621](https://github.com/EffortlessMetrics/ripr-swarm/issues/13621),
[#15970](https://github.com/EffortlessMetrics/ripr-swarm/issues/15970).

Support-tier impact: Python preview adapter output only; no support-tier
change. See: [docs/status/SUPPORT_TIERS.md](../status/SUPPORT_TIERS.md).

Policy impact: no dependency, network, workflow or security-policy changes.

## Problem

A Python return-value change inside a guarding `if` arm executes only when a
call's inputs satisfy the guarding comparisons. Before this gate, a strong
exact-value oracle on inputs that all fail the guard read `exposed`: the
assertion pins the returned value, but the changed line never runs under any
observed input, so the oracle passes either way. Reach plus a strong oracle
is not exposure when the oracle never sees the new line run; the verdict was
a false `exposed` that told the user the change was already pinned.

## Behavior

For a Python `return_value` or `field_construction` (#13621, a changed
dict/field value such as `return {"status": 422}`) probe on an added line inside one or more
guarding `if`/`while` arms, the classifier reads the enclosing conditions
from the new-side source and the literal arguments the strong related tests
bind:

- When every strong related call provably fails at least one guarding
  comparison, the changed line never executes under an observed input. The
  finding fails closed to `weakly_exposed`, naming the guarding condition as
  the missing discriminator and surfacing the literal inputs the strong
  calls bind as observed values, the way the predicate boundary rule does.
- A row with an unevaluable guard is never excluded: one unreadable input
  keeps the existing verdict. Shapes that fail open (keep the pre-gate
  verdict) include an `else` that closes a `for`/`while`/`try` rather than an
  `if`/`elif` chain, `elif` arms read by their own condition,
  guards containing `or`/`not` boolean syntax anywhere in the WHOLE
  condition (the check runs before any `and` conjunct is evaluated, so a
  false leading conjunct cannot exclude a row a later `or` lets in,
  #7874), a parameter the owner rebinds before the guard (plain,
  single- or multi-character augmented, annotated, destructuring-target,
  or `for`-target assignment), computed operands, non-literal call rows, a
  strong related call that binds no row (a `*args` unpack or unreadable
  argument list), and entries without source (repo mode, deleted lines,
  the old test harness).
- Fallthrough (#9002): a changed return that follows a simple `if X:` in its
  own block whose body ends in a top-level `return`/`raise` (no `elif`/`else`
  chain) runs only for inputs that fail `X`. When every strong related call
  provably satisfies at least one such preceding early-exit condition, the
  finding fails closed to `weakly_exposed` with missing discriminator
  `not (X)`; the reason says each call satisfies at least one early-exit
  condition, since different calls may take different exits. Lines inside
  triple-quoted strings are not code and are never read as early exits. A
  call that misses every exit, a body that does not always leave, and
  unreadable guards keep the existing verdict (nested and chained exits:
  "Every statement form" below).
- Enclosing exits (#17965): the same early-exit reading applies one level
  out at a time. An `if X:` exit that precedes the header of a block holding
  the changed line (an `if`, a loop, a `try` clause, a nested `def`) leaves
  the owner before that header runs, so a call that satisfies `X` never
  reaches the line (`if n >= 90: return "A"` above `if n >= 50: return "C"`
  under `grade(95)`). The walk stops at a less-indented line that is not a
  block header, and it never reads an exit nested in another block, so a
  `raise` inside a `try` body is not an exit for the code after that `try`.
  The reason states only what holds for the observed inputs (#17848): it says
  each input exits only when every one does. When some calls exit and the
  others fail a guard, it says each input does one or the other and names both
  condition lists. It names an exit only when some call takes it, and a guard
  only when some call fails it. It says no input satisfies a guard only when
  every call provably fails that guard, so a guard ripr cannot evaluate is
  never called unsatisfied.
- Calls that raise first (#21846): a related call that raises before the
  changed line runs it no more than a call that leaves a guard untaken, so it
  does not keep the verdict. It is set aside, and the finding fails closed
  when every remaining call is excluded as above. The reason names the test
  lines of the calls set aside. Only a call that is the whole body of a
  `pytest.raises` / `assertRaises` / `assertRaisesRegex` block, or the call of
  the callable form, is read, because a passing test shows that it raised. It
  stopped before the changed line when a guard, exit or chain comparison above
  the line orders two scalar literals Python cannot order (`"a" > 5`,
  `None < 1`). In an enclosing guard any `and` operand may be that comparison;
  in an exit or chain condition it must be the first operand, since a false one
  ahead of it would let the call reach the line. A call is set aside only when
  the tests give the owner no input the rows do not show, and every related
  call, whatever its assertion, is excluded or raises first: a helper, an alias, a
  fixture, `map(clamp, ...)` or `apply(cap, 9)`, where `cap` calls the owner,
  in the test file keeps the existing verdict, and so does a test in another
  file that imports the owner's module itself, a name of it that may lead to
  the owner, or a module whose module-level imports lead to it. A path in
  another file that no such import shows (an import inside a function or a
  `try`, a fixture of another `conftest.py`, an
  inherited test method, `pytest.importorskip`) is not seen: the finding then
  reads as it does without the raising call, as every reading of this rule does
  (#22016).
  Every call that remains must be shown to leave: one that is only not shown to
  get past a loop or `match` exit (#20142, below) keeps the existing verdict
  beside a raising call.
  A test of another function of the module is accepted when nothing that
  function names leads back to the owner and nothing on the way imports from
  outside the standard library, uses `global`, calls the result of a call or a
  subscript, or uses a known way to look a name up at run time (`getattr`,
  `globals()`, `module.__dict__`, `inspect`). A class and its methods are
  accepted on the same terms, as RIPR-SPEC-0028 says (#22099). A method, a
  decorated owner (other than
  `staticmethod` and `classmethod`), a `raises` block nested in the test's own
  `try` or `with`, a bare `raises`, and a call that raises for any other reason
  (`int("a")` above the line) keep the existing verdict.
- An earlier exit is read only for names the function has not given a new value
  above it. The colon that ends an `if`, `elif`, `while`, `for` or `match`
  header (`match top:`, `if not top:`) gives the name before it none (#22125);
  `top: int = 9`, `case top:`, `with f() as top:` and `if (top := 9):` do.
- Every statement form (#20142): the exits are read from the parsed module,
  so a one-line `if X: return ...` reads as the two-line form does, and so
  does an arm whose body leaves through a nested `if`/`else`, a `while X:`
  body, or an `elif` arm below arms that all leave. A statement that leaves
  on every input (`return`, `raise`, an `if`/`else` or `match` whose arms
  all leave, `while True:` without `break`, a `for` over a non-empty literal
  display, a `try` whose body and handlers all leave) means the changed line
  runs under no input: the finding is `weakly_exposed`, says so, and names
  no missing input. A `for` whose body leaves excludes every input not shown
  to iterate nothing, with missing discriminator `not (len(xs) > 0)` for a
  parameter `xs`; a `match` with a leaving `case` excludes every input not
  shown to take none of those cases (literal, singleton, sequence, `_`,
  capture, `|` and builtin class patterns are read). Unlike an unread `if`
  condition, an undecided loop or `match` exit is not a proof that the line
  runs: the finding is `weakly_exposed`, says no input is shown to get past
  it, and names no missing input; where a message-pin reading already
  withholds credit, that reading is reported instead, since it names the
  missing check. A `try` body that only may raise, a
  `with` body, and an exit nested deeper (a `return` under an `if` inside a
  loop) are not read and keep the existing verdict, as does a run with no
  readable call row.
- Changed `elif` (#21441): its condition is tested only for inputs that no
  earlier arm of the chain takes, so those arms are read as the chain
  conditions of an `else` arm are. In `if x > 1: ... elif x in (1, 3):` the
  call `f(3)` never makes the changed comparison, and the reason says that the
  line is reached only when no earlier arm is taken.
- Else arm (#9184): a changed line inside the `else:` of an `if`/`elif`
  chain runs only for inputs that fail every chain condition. When every
  strong related call provably satisfies at least one condition of that chain
  (the same readable-comparison evaluation as an early exit), the finding
  fails closed to `weakly_exposed` with missing discriminator
  `not (X)` (one `not (...)` per chain condition, joined by `and`); the reason
  says the line sits in the else arm, which is entered only when none of the
  chain conditions hold, and each strong related test input is kept off it by
  this chain or an enclosing guard. A call that fails every chain condition enters the arm and keeps the
  existing verdict, as do a chain condition the guard-form reader below cannot read
  (an operand outside its list, a conditional expression `a if b else c`), an
  unreadable row, and an `else` that closes a `for`/`while`/`try`.
- Other statements in the arm (#15970): whether a line runs does not depend
  on its shape. A local assignment (`m = 2 * months`), a call statement
  (`LOG.append(m)`) and a continuation line of a wrapped statement
  (`label, m` inside `text = describe(`) in a function or method body are
  read by the same enclosing-guard walk as a `return`, with the same
  fail-open shapes, and fail closed to `weakly_exposed` naming the same
  guard. A continuation line is nested where its statement opens, so the walk
  starts from the opening line. A changed `if`/`elif` condition keeps the
  predicate boundary rule and a conditional expression keeps its own
  unreached-arm reading (#9184); the guard walk applies when neither names a
  gap. An edit of one arm of a conditional expression moves no limit (#23493).
  Related tests that hold only assignments, calls, assertions and loops are run on
  both versions: the predicate boundary rule does not apply when an assertion
  holds on the new version and fails on the old one, whatever the condition,
  and a test whose assertions all hold on both gives no credit. For the tests
  that cannot be run, the rule does not apply when a strong call whose whole
  result (not `sorted(f(9))` or `f(9)[0]`) a strong assertion compares takes the
  changed arm. It does not apply either
  when all strong calls are read and take the other arm. There the condition is
  read as a parameter, `not` before one, a comparison, or such tests joined by
  `and`; a comment at the end of the line is left out. A `raise` in the arm is read the same way: a message assertion on
  another arm that happens to tell the edited messages apart never sees the
  edit. Class-body and module-body statements are not read: the call rows bind
  the parameters of the owner, and those bodies have none. That refusal is a
  conservative scope limit; no observed case depends on it.
- Fail-open readings these shapes lean on (#15970): a guard parameter rebound
  as the last target of a bracketed list (`(unit, n) = (flag, 5)`) is a
  rebinding, so the guard is not evaluated against the call-time argument;
  and the body of a preceding `if` is read without its string text, so a
  multi-line string whose closing line reads `return ..."""` is not an early
  exit. The scan before the guard also reads a line with a non-ASCII
  character in code as a rebinding of every name: Python treats identifiers
  that are equal under NFKC as one name, so a mathematical-script or
  fullwidth spelling of `kind` binds `kind` without containing its text.
  The cost is stated plainly: one non-ASCII identifier between the owner's
  header and the guard makes every reader of this scan stay silent for
  every name in that owner (this gate, the `match`-arm and `.get`-default
  readings, the guard atoms, and the guard-entry reading that awards
  credit, which then withholds it). When an earlier, less indented `for` or
  `while` line precedes the guard, the scan runs to the end of the file, as
  the ASCII scan does, so non-ASCII code anywhere below counts. The
  bare-parameter condition of a conditional expression refuses the same way
  on non-ASCII code anywhere in the owner's body. Non-ASCII text in a
  string, docstring or comment is not code and binds nothing; when the
  string reader cannot follow an f-string somewhere in the module to the end
  of the text, such text counts as code (#13769).
  Still missed: an NFKC rebinding on the line where an earlier multi-line
  string closes, when the string's last line holds a quote or `#`
  (`it's"""; <spelling> = "error"`), and one on a one-line `def`.
  Not covered: the readers that report a gap on a rebinding they do not
  model (the membership rule, the boundary rule and the range rule) keep the
  exact binding lines, so a non-ASCII local does not give a new gap there,
  and an NFKC rebinding stays unread by them and by the lookup-table
  subscript reading (`binds_name`).
  The same scan reads four more statement shapes as rebindings (#19502): an
  `as name` target that does not end its line (`with a() as name, b():`, a
  parenthesized `with` item on a line of its own) or sits in a bracketed
  target list (`as (name, other)`, `as [name]`); any bare mention of the
  name on a line that starts with `case` (a capture such as `case (name,):`;
  a name the pattern's guard only reads, a call statement `case(name)` and
  ` as name` inside a string count too); an `async for` target; and an
  `import` statement that binds the name. Before, the guard was evaluated
  against the call-time argument although the statement had replaced it, and
  a test that enters the branch read as excluded. `owner_binding_lines`,
  which the gap-reporting readers use, is unchanged. Multi-line `for` and
  `case` headers read their full joined target list, including a target split
  across lines (`for (` / `    num,` / `) in`) and bare continuation target
  lines ending in a comma. Still missed: an import line with a trailing
  comment (`from m import name  # note`).
  A call argument followed by a comma is no destructuring target (#23254):
  `value = lookup(word, table)` binds only `value`, so the guard below it is
  still read against the call-time argument. A name followed by a comma is
  let go only when the parentheses of a call opened on the same line hold it
  (`lookup(word, key=1)`, `d[g(word, 1)] = 2`, `make()(word, 1)`), and only
  in a source with no line that starts with `case`: a class pattern
  (`case Point(x=word, y=1):`, over one line or several) captures inside what
  reads as a call, and one line cannot tell the two apart. A source with a
  carriage return that no line feed follows keeps the earlier reading too:
  Python ends a line there and the line reader does not. Every other such
  name still counts as rebound, because one line cannot tell a target from a
  value: a display (`value = [word, 1]`, `value = {word: 1, "a": 2}`), a
  list that began on an earlier line or goes on below (`first = (word,` /
  `other) = pair`), a parenthesis after a keyword (`for(word, other) in ..`),
  a name after `as`, a name behind an open string or a comment mark, and any
  line with a triple quote. The rebinding check inside a loop body and the
  builtin-name check of the arm reader see single lines only and keep the
  earlier reading throughout. Still missed, as before: a target list split
  over lines with no `=` on the name's line.
- Equality follows Python semantics for scalar literals: `True == 1` and
  `False == 0` hold, and `2 == True` does not, so a bool call argument is
  not excluded by a numeric guard (or vice versa).
- Ordering comparisons never order across kinds (a string against a number
  is unreadable, which fails open). Integer literals order exactly as
  Python does beyond f64 precision (`9007199254740993 > 9007199254740992`
  holds): both integer-form operands compare as `i128`, refusing on
  overflow, while float literals keep the f64 path because Python rounds
  them at parse time too (#7874). An integer against a float is ordered on
  the f64 path only while the integer's magnitude is at most 2**53, where it
  is an exact f64; beyond that the comparison is unreadable
  (`9007199254740993 > 9007199254740992.0` holds in Python, and both sides
  round to one f64), which fails open (#13769).

## Understood guard forms

Beyond `left <op> right` comparisons, `guard_atoms.rs` reads a closed
allow-list of guard forms against the same literal call rows. Each conjunct of
an `and` chain (split outside quotes and brackets) may be:

- `NAME is None` / `NAME is not None`;
- the truthiness of a bare `NAME` (`None`, `False`, `0`, `0.0`, `''` and an
  empty list, tuple, set or dict display are falsy; any other literal and a
  non-empty display are truthy), including a flag that a test omits and so
  takes its literal default;
- `not` over any one of the forms here (`not flag`, `not x is None`);
- `NAME in <literal display>` / `NAME not in <literal display>`, where the
  display is a list, set or multi-element tuple of scalar literals;
- an `and` guard that holds a call or a walrus (#17965): Python evaluates
  the operands in order and stops at the first false one, so an operand ahead
  of the first call or walrus is read with the call's own values. One that is
  false for a row excludes the row: `display_name(None, "guest")` never
  enters `if name is not None and name.strip():`. An operand at or after the
  first call or walrus never excludes a row, because the call may change what
  it reads (#14273); a true or unread leading operand leaves the row its
  credit; and a condition with a top-level `or` beside the call is refused
  whole;
- `NAME in CONSTANT` / `NAME not in CONSTANT`, where `CONSTANT` is a
  module-level tuple of scalar literals that the module binds once, at top
  level, and never rebinds (`membership_constant.rs`, #17965). It is read as
  the display it names. The owner must not shadow the name (a parameter, a
  binding before the guard, a `global`/`nonlocal`/`del` of it, or any nested
  `def`, `class` or `lambda`), and no related test or fixture it requests may
  name the constant or assign it as an attribute. A list, set or dict
  constant can be changed in place and is not read, so it keeps the credit;
- a comparison whose operand is closed integer arithmetic
  (`integer_expression.rs`, #17965): `size < 1024**3` reads as
  `size < 1073741824`, and a call argument or parametrize row `1024 * 1024`
  binds `1048576`. The expression holds only decimal integer literals, unary
  `+`/`-`, binary `+`, `-`, `*`, `**` and parentheses, a `**` exponent is
  non-negative, and every intermediate value fits the reader's integer range.
  A name, call, float, division, floor division, modulo, shift or bit
  operator is not modelled: the operand stays unread and the row keeps its
  credit;
- a comparison against a module constant bound to such arithmetic (#17965):
  with `GB = 1024**3` bound once at module level, `size < GB` reads as
  `size < 1073741824`. The binding follows the stability rule of the literal
  constants (bound once, no `global` writer, no attribute write, no dynamic
  namespace write). Arithmetic over another name (`MB = KB * 1024`) is not
  read;
- `NAME.startswith(ARG)` / `NAME.endswith(ARG)` (`str_affix_guard.rs`,
  #17965), where `ARG` is one plain string literal or a tuple of them and the
  call row binds `NAME` to a plain string literal. A `str` instance's methods
  cannot be replaced, so the call is the builtin one and changes nothing
  another conjunct reads. A start or end index, a keyword, a name or call in
  the argument, a prefixed, escaped, triple-quoted or concatenated literal, a
  receiver that is not a bare name, and a binding that is not a plain string
  are not read: the conjunct keeps its call, and the row keeps its credit;
- `isinstance(NAME, C)` where `C` is `int`, `float`, `str`, `bool` or a tuple
  of them and none of those builtins is rebound (`isinstance(True, int)`
  holds). A rebinding includes a module-level shadow and a patch through the
  builtins module or an alias (`builtins.isinstance = f`, an annotated
  `b.isinstance: object = f`, a tuple, list or chained target
  `b.isinstance, other = f, g`, augmented assignment to a builtins-module
  attribute or subscript (`b.isinstance += 1`, `builtins['isinstance'] |= f`),
  a tuple/list/parenthesized target split across physical lines or continued
  with `\`, a `for` or comprehension target (`for b.isinstance in items`,
  `[0 for b.isinstance in items]`), a `with ... as b.isinstance` target,
  `setattr`, `vars(builtins)[..]`); a bare
  annotation, a use inside a call or subscript key, a comparison, a
  right-hand-side, iterable or context-expression read and a plain
  `for x in items` / `with ctx() as x` are not rebindings (#12183, #12206,
  #12222, #12592, #12593, #12591), and neither is text inside a string
  literal (`f"cannot convert to bool: {val!r}"`), unless the line holds a
  walrus, which can bind inside an f-string (#17393). A literal list, tuple,
  set or dict display bound to `NAME` satisfies none of these classes
  (`to_bool([])` never enters `if isinstance(val, str):`, #17393); a class
  outside the list (`list`, a user class) is still not read;
- a `for TARGET in NAME:` header, read as `len(NAME) > 0` over a literal
  display or string, so a loop body never runs for `total([])`;
- `len(NAME) <op> N` (#17965) for `==`, `!=`, `<`, `<=`, `>` and `>=` against
  a non-negative integer literal, while `len` is not rebound. The length is
  the character count of an escape-free string literal or the element count
  of a literal display whose elements are distinct strings or distinct
  integers (a set display drops equal elements, and `1`, `1.0` and `True`
  are equal), so `if len(x) > 5:` never runs for `size("abc")`;
- `isinstance(NAME, C)` (#17965) also reads `bytes`, `bytearray`, `complex`,
  `list`, `tuple`, `dict`, `set` and `frozenset` for a scalar literal, which
  is an instance of none of them. A bytes literal, a display and a project
  class stay undecided;
- a top-level `or` (#17965). `or` binds looser than `and`, so the condition
  is read as a disjunction of conjunctions of the forms here. It is false
  when every operand is provably false, and true at the first provably true
  operand when every operand before it was read. An operand the reader
  cannot read ends the read with no answer: it may hold, and it may raise
  before a later operand runs. A condition holding a call other than the
  two call-shaped forms, a walrus or a conditional expression is not read,
  and neither is one with an `or` inside brackets other than the grouped
  operand of the next entry;
- a parenthesized operand, and `not` over a comparison, a parenthesized
  operand or another `not` (#17965). `(a > 5 or b > 5)` standing as one
  operand is read as its own condition by the rules here, and `not` reverses
  an operand that was read: `shipping_label(None, False)` never enters
  `if not (weight is None or express):`, and `grade(9)` never enters
  `if not a > 5:`. An operand that was not read stays unread under `not`.
  The parentheses must enclose the whole operand and hold one expression: a
  tuple, an empty pair, a generator expression and a lambda are not read;
- a test for a keyword of the owner's `**kwargs` that no code of the workspace
  passes (`unpassed_keyword.rs`, #23186): `"k" in kwargs`, `"k" not in kwargs`,
  and `kwargs.get("k"[, default])`, or a local that one statement at the top of
  the body binds to such a `get` or `pop`, read as its default in `X is None`,
  `X is SENTINEL` for the default's own name, `X == literal` and as a truth
  value. The owner may only read `kwargs`, pass it on as `**kwargs`, or store
  other literal keys in it. The keyword counts as passed when any function,
  method or statement of a workspace file, other than the owner, names the owner
  and spells the keyword (`f(x, k=1)`, `partial(f, k=1)`, the string `"k"`) or
  passes `**` of a value that is not its own `**` parameter. Code that forwards
  its own `**` parameter to the owner, or imports it under another name, is
  followed by its name in the same way. Once any such code uses the owner as a
  value (`run(f)`, `self.fn = f`, `TABLE["f"] = f`, `return f`), or forwards
  under a decorator or in a dunder method, it may be called from anywhere: then
  the keyword counts as passed when any code of the workspace other than the owner
  spells it or passes such a `**`. A name in `__all__` is no use. The owner's own
  call of itself with the keyword, or with a `**` that is not its own, counts as
  passing it. Names are followed, not objects, except that a file which only
  imports another module's function of the owner's name is not read. The keywords
  of `sorted`, `min`, `max` and `.sort` do not count. A
  dunder method and a decorated owner are not read.

A row is excluded exactly as for a comparison: the conjunct is provably false.
Everything else keeps the existing verdict, documented as the known limit: a
guard outside this list (`callable(x)`, `x.attr`, a call, a computed operand),
an `or` with an operand outside this list, a name the owner rebinds before the guard, a container the owner may have
changed before the guard (any earlier mention other than a pure condition
test), a non-literal or unbound argument, and an `except` arm. Whether a test
raises is not a literal input, so `except ValueError: return -1` is not
demoted. Plain comparisons and the credit-side reader (#9833) are unchanged.

## Unreached `match` arms and `.get` defaults (#9429)

The same all-rows-excluded rule covers two more branch shapes, in
`arm_activation.rs`:

- A changed line directly in a `case` arm of `match NAME:` where `NAME` is an
  owner parameter the owner does not rebind. A row is excluded when its
  literal binding matches an earlier unguarded arm, or does not match any
  alternative of the changed arm. Patterns read: scalar literals (compared
  with Python `==`, so `True` takes `case 1`), `None`/`True`/`False` by
  identity, builtin `int()`, `float()`, `str()`, `bool()` class patterns,
  `_`, a capture name and `|` alternatives. Any other pattern, or a guarded
  earlier arm, leaves the row not excluded.
- An edit that changes only the literal default of `TABLE.get(key, default)`,
  where `TABLE` is one module-level dict literal of scalar keys that nothing
  in the file but `.get` reads touches and no related test mentions or
  rebinds. A row is excluded when its literal key equals a table key. A
  related test with setup it does not name (a fixture or hook in a
  `conftest.py` up its directory chain, an autouse fixture or setup hook in
  its own module) can have the table emptied before the call, so the rule
  does not read the table for it. The same holds when the test's file spells
  the table's own name outside its test functions (a fixture the test
  requests, a helper it calls), or when that code cannot be read for names
  (an f-string field holding a quote). Setup here means code the runner
  executes around the test without the test body naming it; a function with
  an assertion-like name (`check_label`) or an ordinary method of a test
  class runs only when a test calls it, so its presence alone leaves the
  rule in place (#19567). A fixture the test requests by parameter (a
  parameter a parametrize mark fills directly is not one; an `indirect=`
  one is), a decorator on the test other than `pytest.mark.parametrize`,
  and a module whose `def` or `class` headers can run code do run before
  the test's lines, so the rule does not read the table for such a test.
  A `pytest_*` hook defined or assigned on a test class runs at collection,
  and a helper the test's file binds outside its test functions (a `def`, a
  `class`, or an assignment whose value is not a plain literal) can reach the
  table through another module when the test mentions it (`self.empty()`,
  `map(_wipe, rows)`, a module list of hooks), so either also leaves the
  table unread. So does a function the file defines that is named anywhere
  outside a function body (`pytest_generate_tests = check_gen`,
  `ids=check_ids`, a module list of hooks), since the runner can call it
  without the test naming it. Such helpers are read at module and class
  level and inside their `if`, `try`, `with`, loop and `match` blocks, `for`
  targets included. A parametrized test can receive a helper as a row, so a
  test whose rows are not read, or whose rows name such a helper, is not read
  either. A helper the test does not mention, even one that calls the owner,
  leaves the rule in place. A helper reached by a name built at run time
  (`getattr(self, f"_prep_{k}")`), a test-file fixture applied only by an
  ini `usefixtures` option, an alias of the table, its name in a
  string (`getattr(m, "TABLE")`), a helper imported from another module and
  an earlier test that changes the table are not seen (#19200).

Both fail open exactly like the guard rule: an unbound call row, a `*args`
unpack, a non-literal input or any unreadable structure keeps the existing
verdict. A derived observation (`Owner.make().method()` where the edited
constructor argument only reaches the assertion through `method`) is not
covered and still reads `exposed` (#9429, third shape).

## Unentered `except` handlers and `try ... else` clauses (#17965)

The same all-rows-excluded rule covers a changed line inside an `except`
handler or the `else` clause of a `try` statement, in `handler_entry.rs`. A
handler runs only when the `try` body raises and the `else` clause only when
it runs to its end, so a row is excluded from a handler when the body
provably completes or returns, and from the `else` clause when the body
provably raises or returns.

The body is read only when every statement is a one-line `return`, a
single-name assignment, a bare expression or `pass`, and the only expressions
that can raise are, on an owner parameter the owner has not rebound:

- `int(p)` and `float(p)` with the builtin intact. A short unsigned digit run
  (number, string or `True`/`False`) completes; `None` raises; for `int` a
  string of ASCII letters and digits holding a letter raises. Signs,
  whitespace, exponents, prefixes, escapes and long inputs are not decided.
- `TABLE[p]` on one module-level dict literal of scalar keys that nothing in
  the file stores to or passes on and no related test mentions or rebinds. A
  held key completes and a key equal to none raises.

Everything else fails open and keeps the existing verdict: any other call,
attribute or operator in the body, a nested block, a `try` under a loop,
`with`, `match` or nested `def`, a row without a literal binding, or an
outcome the list above does not decide. "Entry not shown" is not a gap: on
the schema package all 123 `exposed` real mutants inside a handler or
`try ... else` were caught by the suite, so only a proof that no observed
input enters withholds credit. Unreadable `if` guards are not covered and
still read `exposed`.

## Unentered loop fall-through returns (#17965)

The same all-rows-excluded rule covers the fall-through `return` of a
search loop, in `loop_entry.rs`. When the loop's whole body is
`if <element> == <key>: return ...` over an owner parameter, the `return`
after the loop (or the one in its `else` clause) runs only for an input no
element equals, so a row is excluded when the literal key it binds is
among the literal elements it binds the sequence to.

The loop is read only when it is a `for` over an owner parameter, bare or
through `enumerate(<parameter>)`, whose body is exactly that one `if` and
its `return`, with neither the sequence nor the key parameter rebound
before the loop and the sequence not named there in a way that could
change it (below). The comparison may read `<element> == <key>` or
`<key> == <element>`, and literal equality follows the same Python
semantics as the guard rule.

Everything else fails open and keeps the existing verdict: a `while` loop,
an extra loop-body statement, a `break`, a sequence that is not an owner
parameter, an element compared against a literal, a row without a literal
binding, an element comparison the literal reader does not decide, and an
`if` inside a loop body whose fall-through is not such a `return`. Only a
proof that every observed input returns from inside the loop withholds
credit; an input the loop does not return for keeps `exposed`.

The sequence could change in place wherever its name appears: a method or
subscript, an alias (`ys = xs`), a helper call (`add(xs)`),
`list.append(xs, 1)`. Any mention refuses the reading except as the only
argument of a builtin that cannot change it (`len`, `print`, `sum`, `min`,
`max`, `any`, `all`, `bool`, `repr`, `str`, `sorted`). A module that binds
one of those names, or `enumerate` in the loop header, refuses it too.

## Added conditions no observed input makes true (#21599)

The header of a newly added arm hides an edit the same way its body does.
When a diff adds `if X:` together with its whole body, and `X` is provably
false for every strong related call, each observed input runs the code it
ran before the change, so a strong assertion passes on any condition that
is false for those calls. The header reads `weakly_exposed` and names `X`
as the missing input (`added_condition.rs`).

The reading engages only when the header is a one-line `if X:` with no
counterpart in the old file and no `elif` or `else` arm; every line of its
body was added by the same diff, pairs with no removed line, and carries a
text no removed line carries; the diff removes no `if`, whose other answer
the observed inputs may have had; every strong related call binds readable
inputs; the owner is a module-level function that does not call itself
(a base class or a protocol calls a method under no name this reads); and the workspace names the owner
only on its own `def` line, on import lines that keep its name, and in test
calls a call row was read for. A helper, a fixture, another caller, an
alias, a renamed import, `partial`, `getattr` or a test with a weaker
assertion may pass an input no row holds, so each of them keeps the
existing verdict. Every operand Python evaluates must be read, in its
short-circuit order: an operand that cannot be read may raise, which a test
notices. A grouped `and` / `or` inside an operand is not read. An added body that holds a `yield`, an `import` or a compound statement, or binds a name the function spells elsewhere that is not a parameter, changes the function for every input and keeps the existing verdict. `X` is read with the guard
rule's own condition reader, so a parameter rebound before the header, a
call, or a non-literal row leaves it undecided.

Everything else keeps the existing verdict: a header that replaces an old
line, a body of moved old code (it stops running for the observed inputs,
which a test can notice), an `elif` or `else` arm (it starts running for
them), a multi-line header, an `elif` header, a recursive owner, and a call
whose arguments are not read. A condition every observed input makes true
is not read either.

## Unentered `if` arms inside a loop body (#17965)

The same all-rows-excluded rule covers a changed line inside an `if` arm
in a loop body, also in `loop_entry.rs`. When the loop's first statement
is `if <element> <op> <literal>:`, the arm runs only for an element that
satisfies the comparison, so a row is excluded when every element of the
literal display it binds the sequence to provably fails the comparison
(`count([1, 2]) == 2` against `if x < 0: c += 10` inside
`for x in xs:`).

The shape is read only when the changed line sits directly in the arm
(not in its `else`, and not in a nested block), the loop is a `for` over
an owner parameter, bare or through `enumerate(<parameter>)`, whose
first statement is that `if`, the sequence is not rebound before the
loop, neither the sequence nor the element is rebound in the loop body,
the sequence is not named in the preamble or the loop body in a way that
could change it (as above; inside another loop, the rest of the owner is
read too), and the condition is one comparison (`==`, `!=`, `<`, `<=`, `>` or `>=`) between the element and
one literal, in either order. Literal comparison follows the same
Python semantics as the guard rule.

Everything else fails open and keeps the existing verdict: a `while`
loop, a statement before the `if`, a changed line in the arm's `else`, a
boolean or call condition, a comparison against a parameter or a
computed operand, a non-literal row, and an element comparison the
literal reader does not decide (a string element against a numeric
bound). Only a proof that no observed element satisfies the condition
withholds credit; an element that satisfies it keeps `exposed`.

## Changed loop conditions that decide every element alike (#23715)

The same reader covers an edit to the loop's `if` header itself. When the
changed line is the `if <element> <op> <literal>:` that opens the body of
such a loop and its earlier text was also one comparison between that
element and one literal (`if x > 10:` edited to `if x >= 10:`), a row
whose every element gets the same answer from both comparisons takes the
same path through the loop under either. When that holds for every row,
no strong oracle can notice the edit and the finding reads
`weakly_exposed`. The finding says that the loop takes the same path as
before the change, lists the sequences the calls pass, and names the missing
check as an element (`10 in xs`) when one of the two literals, or an integer
beside one, is decided differently; otherwise it asks for an element the two
conditions decide differently.

Every limit of the section above applies. In addition the verdict is kept
when the earlier text is any other shape (a boolean or call condition, a
comparison against a name, a `while`), when its indentation differs, and
when either comparison cannot be decided for some element. One element
the two comparisons decide differently keeps `exposed`.

The rows must also be every way the tests run the owner, because the
element that tells the two conditions apart may arrive by another route.
The verdict is kept when a test names the owner anywhere but in a read
call (a weaker assertion, an alias, `partial`, `map`, `getattr`), when
code outside the test functions of a test file names it (a helper, a
fixture, `setUp`, a module-level value, a class attribute) or that code
was not read, when the owner's own file names it outside its `def` line
(an `__all__` entry counts), when the owner has a decorator (it may keep
the owner for a caller that never names it), and when the owner calls
itself. Only a call written with its display is read: a parametrized or
looped case hands the test a name, and the test may change that list
before the call (`xs.append(10)`), so a row from such a case keeps the
verdict.

Not seen, as under the caller limit of #19203 below: a use of the owner in
a file that holds no collected tests. That covers a helper or a fixture in
`conftest.py` or a plugin (the finding then names that route and asks to
check it first when `another_route` reads it), a re-export under another
name (`from mod import tally as count` in a package `__init__`), a test
body inherited from a base class in a file with no test of its own, a
`getattr(mod, "tally")` string lookup outside the test functions,
reflection over the module (`inspect.getmembers`, `vars(mod)`, `dir(mod)`),
a caller in another production module and a doctest in another module. A
test that supplies the deciding element only that way leaves the finding
`weakly_exposed` with advice it already satisfies.

## Callers outside the row set (#19203)

Every reading above draws its rows from owner calls in related tests. A test
that reaches the owner only through a caller (the bounded `helper_owner_call`
scan of #4568 and #12955) is not a related test, so its input is not a row and
may be the very input the reading tells the user to add.

When the caller is a pure forwarder, its calls are read as owner rows. A pure
forwarder is an undecorated top-level function in the owner's module whose
one-line header has no defaults, `*args`, `**kwargs` or `/` and `*` markers,
whose body is the single statement `return owner(p1, .., pn)`, and whose
parameters `p1 .. pn` are the owner's first parameters by name (any owner
parameter after them has a default). Its result is the owner's result for the
same arguments, so `assert parse("x") == -2` observes `to_int("x")` exactly.
The reading is then evaluated over the owner rows and the forwarded rows
together: a forwarded input that enters the changed arm refuses it, and one
that misses the arm (`parse("4")`) leaves it in place. A forwarder imported
under an alias is read through the alias.

Any other caller is not read and leaves the reading in place, as before this
rule: a caller that replaces or transforms its input (`return to_int("y")`,
`to_int(s.lower())`), one with its own guard, one in another module that is
not a forwarder (ungraded reach), or one reached through further hops. Its
test's input says nothing certain about the owner's input, and refusing the
reading for it credited changed arms no observed input enters (review of
#19443). The cost is advice that can ask for an input such a caller test
already supplies, a missed advisory rather than a wrong credit.

Only a forwarder test that can run and whose strong assertion calls the
forwarder itself counts. A test with a recognized execution control (a skip, a
`skipif` or an empty table) may never run, so its input is not observed. An
exact assertion about another function in the same test (`assert len("abc") ==
3` beside `assert parse("x") is not None`) says nothing about the forwarder's
inputs. A chained receiver reading is about what the assertion reads, not
which inputs run, and is unaffected.

The predicate boundary reading (`boundary.rs`, "no strong related call places
`x` equal to N") reads forwarded rows the same way (#19441). When the owner
rows alone place no input on the boundary, it is read again with the pure
forwarder tests added: a forwarded call on the boundary (`check(10)` for a
changed `x > 10` in `big`, where `check(x)` returns `big(x)`) withdraws the
reading, and a forwarded call off the boundary leaves it in place.

### Other forwarders and other tests of them (#21491)

`forwarder_rows.rs` reads more shapes under a closed rule. The forwarder may
stand in another project file that imports the owner by one exact
`from core import big`. Its parameters may have names of their own, but not
the name of another owner parameter. It may pass one by keyword when the owner's
parameter has the same name (`big(x=x)`), hold the result in a local (`out = big(x)`, `return out`) and
have a docstring. It may add a number, a bool, `None` or a plain string of its
own after them or by keyword (`big(x, 3)`, `big(x, limit=3)`): that literal is
an input of the parameter it goes to (#22645). Both functions are the one
definition of their name in their file, and nothing in that file rebinds it.

A test supplies its inputs only when all of these hold:

- It reaches the forwarder by imports of it or of its module (`check(10)`,
  `app.check(10)`) whose names nothing else in the test or its file binds.
- Its body holds only imports, assignments, calls, assertions, `with` blocks
  and `for` loops, and itself does nothing that may leave it early: no `if`,
  `try`, `return`, `raise` or `pytest.skip`. A helper that skips and a
  decorator that swallows a failure are not seen, as for a direct call.
- Every mention of the forwarder is a call whose result the test pins:
  `assert check(10) == "big"` or `self.assertEqual` with a literal, a local
  that holds the result and is only compared so in the same block, or a call
  that is the whole body of `pytest.raises(..., match=...)`. A parametrize
  argument counts as a literal when all its values are, and so does the target
  of a loop over literals. The body binds none of these names another time and
  changes no such literal in place through its name. A change through another
  name or inside a called function is not seen, as for a direct call.
- It patches nothing, no fixture or setup hook read around it patches, and
  nothing in its file stores into an attribute named like either function. A
  stand-in that an imported helper, a base class or production code installs is
  not seen.

Such calls withdraw a gap only when the tests above leave one, and not when
each of them can be run and gets the same answer from the old line and the new
one: the gap then reads as it does without them. The two answers are compared
for an edit of one line in an undecorated function. A call the evaluator cannot
run (an unsupported builtin or format) or whose argument beside the one at the
limit it cannot read (an imported constant, a fixture) withdraws the gap, as a
direct call does. When the argument at the limit itself is not read, the gap
stays.

## Literal match alternative edits (#15691)

For an edit to the alternatives of a literal or-pattern on a bare parameter,
each added or removed alternative needs a strong row that changes the selected
arm. A row must get past earlier arms and match the changed alternative under
Python's pattern rules. Numeric patterns use equality and singleton patterns
use identity: dropping `True` from `case 1 | True` changes no selected arm and
gets no card, while dropping it from `case 2 | True` does. A row may pass its
input as a literal expression, `1+2j` included, leave it to the parameter's
default, or bind it once in the test to such a literal. An unrelated
assertion or an unbound input cannot supply a row. A test supplies a row only
when each of its calls to the owner can run: the shared test reader binds
every other argument, the subject is a literal, a default, a bound local or a
value that reader bound, and a parametrized expected value is a literal that
reader reads in every case. A name the test does not bind raises before or
after the asserted call, and the test then fails on both versions. The rule
reads what the shared test reader binds: an argument bound to a list, tuple or
dictionary display, a `*args` or `**kwargs` parameter, a complex number
through a module constant, a parametrize cell or a sibling default, and a
parametrized expected value that is a tuple are not read, and the rule
withholds there. A test that fails to collect for a reason that reader does
not see, such as an undefined `id=` value in a parametrize decorator, keeps
the verdict the generic reader gives.
When a witness is missing, the finding withholds strong credit and names the
first missing case. An altered alternative that an earlier arm or a guard
keeps every input from reaching withholds strong credit without naming a
case, because no row can select this arm through it. For example, removing
`"y"` from `case "yes" | "y"` with
rows only for `"yes"` and `"on"` gives `weakly_exposed` and `val == "y"`.

When a literal is added or removed beside a retained sequence of literal
patterns, a row exercising the sequence alone also misses that edit. Built-in
scalar literals (including strings and bytes) cannot match a Python sequence
pattern. For example, removing `'yes'` from `case [1, 2] | 'yes'` needs a
row on `'yes'`. If a retained pattern could itself take that input, such as
`str()`, the evaluator withholds credit and leaves the distinguishing value
unknown (#16300).

For a whole unpaired `case a | b`, each changed probe from the header through
its suite uses the case on the side that contains it. One distinguishing
member suffices. For an isolated edit in a directly entered match, a direct
literal assertion can pin either of the two different singleton returns
(`True`, `False`, or `None`) from that arm and its first matching successor.
A row that takes a surviving arm leaves both the deleted header and its suite
`weakly_exposed`. A guarded or unreadable selection, compound edit, or equal
return supplies no witness (#16300).

## Guarded self-field credit (#9833, #9868)

A separate credit-side reader can admit an ordinary method's guarded
`self.attr` write only when every readable strong call row enters every plain
`if` ancestor. Unreadable rows and other ancestor forms withhold this new
credit. The context-dunder collection shape uses the same entry fact.

This reader uses native Python tokens for known flow escapes and binding
changes. Escaped quotes cannot hide a return, and comments or multiline
literal contents cannot invent an escape. Parenthesized, destructured,
loop-target, declared or named-expression bindings of an input or receiver
withhold credit. Formal parameters of an unused nested definition do not
rebind the containing method's parameter. Non-space code indentation and a
second statement on the changed physical line remain unsupported.

The shared exclusion reader is not a native literal evaluator. Guard credit
therefore withholds floating-point operands and escaped string values,
including resolved call-row and constant operands, rather than assuming raw
literal spelling establishes native equality or mixed numeric ordering.
Unrelated prefix `or`/`not` expressions do not change that decision; these
operators remain unsupported in the actual enclosing guard.

The changed field must also survive explicit owner writes after the changed
line and explicit test writes between the owner call and selected assertion.
Same-named field assignments, augmented assignments, loop/comprehension
targets or deletions, including writes through possible aliases, withhold
credit. Native AST store contexts distinguish these writes from read-only
truthiness conditions, dictionary keys, slices and call arguments. Replacing
or deleting the instance's `__dict__` withholds credit. Writes and deletions
through `__dict__`, `vars(instance)`, `__setattr__` or `__delattr__` also
withhold credit when the field name matches or cannot be determined. This
includes mapping methods such as `dict.update(vars(instance), last=value)`
and in-place unions. Updating only other literal keys or reading the
namespace preserves the observation. An annotation without a value does
not store to the field. An assignment containing the owner call stores
after that call, including when its target is spelled first. An earlier
semicolon-separated setup remains outside the observation interval.
A later write on an unresolved receiver can conservatively withhold credit
even when that receiver is a fresh object.
Arbitrary helper effects and general object-flow inference remain outside
this bounded reader. Direct-write retention and exclusion-side decisions are
unchanged.

An observation also follows the completed owner call in source statement order.
Native assertion spans distinguish assertions at different columns on one line;
an earlier semicolon-separated assertion does not observe a later call. The
retention interval belongs to the assertion that earns credit, so an earlier
assertion cannot lend retention to a later masked read. Resolved assertion
helpers keep the exact helper-call span; argument evaluation does not establish
that a field captured before the owner call observes its changed value. This
ordering rule governs the effect-channel credit. The separate owner-result
identity branches (owner name, method on a bound receiver, alias, protocol
entry, module call) do not credit a `self` field or module-object field write when
the owner's text holds no `return` and no `yield` as code, because the call
then hands back only the implicit `None` (or a coroutine or generator) and its
result carries no trace of the write (#10178). Only the effect branch, which
reads the field after the completed call, and the changed-token branch, which
reads the written field itself, may credit such a write. Dunder
owners keep their protocol reading. The fact is textual and fails closed toward
the prior reading: a bare or nested `return` leaves the result branches in
force, and a returned changed field keeps its genuine comparison credit.
The result branches are not a general propagation proof.

## Required Evidence

Unit tests cover the fail-open shapes (`or` and `not` guards whole-condition
and after a false conjunct in both operand orders, a rebound parameter
including multi-character augmented and destructuring-target assignments,
comparison-line negative controls, bool/numeric equality, and exact
large-integer ordering) and the end-to-end classification: an
arm-entering input, an unreadable strong call, a rebinding owner, and each
#7874 counterexample keep `exposed`; only the all-rows-excluded case
downgrades. Fixture goldens record the emitted missing-discriminator text
and observed values.

## Non-Goals

This spec does not change the predicate boundary rule, the boundary rule's
own literal equality (its mixed-kind inequality stays conservative for
credit), or any non-Python adapter. It does not evaluate arbitrary Python
expressions: only simple comparisons over literal bindings are read, and
everything else fails open. It does not cover changes without a readable
guard predicate (a pure-expression change).

## Acceptance Examples

1. `def quote(total): if total > 1000: return round(total * 1.02, 2)` with
   the only strong test asserting `quote(100.0) == 105.0` reads
   `weakly_exposed`, naming `total > 1000` with the observed `total = 100.0`.
2. The same owner with a test asserting `quote(2000.0) == 2040.0` stays
   `exposed`.
3. `if total > 1000 or force:` with a test calling `quote(100.0, True)`
   stays `exposed`: the `or` makes the guard unreadable and the gate fails
   open rather than excluding the row.
4. `def quote(total): total = 2000; if total > 1000: ...` keeps `exposed`
   for `quote(100.0)`: the rebinding means the call binding cannot exclude
   the row.
5. `if flag == 1:` with `quote(True)` stays `exposed` (`True == 1` in
   Python).
6. `def label(x): if x is None: return 'nil'` with the only strong test
   asserting `label(3) == '3'` reads `weakly_exposed`: `x is None` is an
   understood guard form and `3` fails it.
7. The same owner with a test asserting `label(None) == 'nil'` stays
   `exposed`: the guard is provably taken.

## Loop-Driven Inputs (#18201)

A strong related test often drives the owner from a `for` loop over literals
(`for i, ch in enumerate("abcde"): assert nth("abcde", i) == ch`). The gate
reads an owner argument that names the loop target as one row per value when
the loop is a closed literal sequence:

- a list, tuple or set display of scalar literals, a string literal, or
  `range(<ints>)`;
- `enumerate(<such a sequence>[, <int>])` under a two-name target, where the
  first name takes the index from the start and the second the item;
- a list, tuple or set display of rows under a tuple target
  (`for word, expected in (("cats", "cat"), ("dogs", "dog")):`, #23254), where
  each name takes its column. Every row must be a tuple or list display with
  as many elements as the target has names and no starred element, and only
  the column that is read has to hold literals. A row that is a name, a call
  or a constant from elsewhere, a row of another length, a nested target,
  and a non-literal in the read column leave the loop unread.

The name must be stored exactly once in the whole test, by that loop target,
and the call must sit inside the loop body; `range` and `enumerate` must be
the builtins; a sequence that is empty or longer than 64 values, a product of
loop arguments past 256 rows, a loop beside a parametrize pairing, or a
`while`/comprehension target stays unread. The expanded rows are a superset of
what the loop runs (a body may skip iterations), which is the safe direction
for a rule that proves every input misses the guard: only this gate reads
them, the credit-side readers keep the unexpanded rows. Example: the guard
body `index = n` under `if index < 0:` reads `weakly_exposed` when every loop
value is non-negative, and stays `exposed` when the loop covers `range(-2, 3)`
or another test passes `-1`.

## Keywords From a Parametrize Column (#21647)

A parametrized test often carries its keyword arguments as a column of dict
literals and unpacks it at the call
(`assert natural(items, **kwargs) == expected` under
`parametrize("items, kwargs, expected", [(["a", "b"], {"max_items": 1}, "a"), ...])`).
Each case then runs the call its dict spells, so the call is read once per
case with the keywords written out (`natural(items, max_items=1)`). An
unpack is read this way only when all of the following hold; any other `*`
or `**` argument leaves the call undecidable, as before:

- the argument list holds exactly one unpack and it is `**NAME`;
- `NAME` is an argname of every recorded parametrize case, and the test body
  binds it nowhere and names it nowhere else;
- the test is a module-level function, every parameter it takes is a
  parametrize argname (it requests no fixture), and each of its decorators
  is a `pytest.mark.parametrize(argnames, argvalues)` call written on the
  test: no `ids=` or `indirect=`, no mark shared through a name, no
  `usefixtures` or wrapping decorator. The dict is one mutable object, and
  any of those can hold it before the call;
- every case's value for `NAME` is a dict display whose keys are distinct
  string literals that spell identifiers and whose values are scalar
  literals (a name in the decorator is read in module scope, not at the
  call);
- the test body holds no branch, loop, early exit or short-circuit
  (`if`, `for`, `while`, `try`, `return`, `and`, `or`, ...) under which a
  case could skip the call: the rows are read per case, and a case that never
  runs the call is no input to it;
- the statement holding the call opens the test body as an `assert`, with no
  other call closed before the `**` argument: a helper called first can skip
  a case with no branch word in the body;
- no key repeats a keyword written at the call (Python refuses that call);
- at least one recorded case's dict holds a key: a table whose read dicts are
  all empty sets no keyword at any call.

The rows are ordinary parametrize case rows: a key that names no
keyword-bindable owner parameter binds nothing, an omitted parameter keeps
its literal default, and a row whose values sit off the changed boundary
earns no credit. Example: `if max_items is not None and max_items < 1:`
edited to `<= 1` reads `exposed` when a case passes `{"max_items": 1}` under
an exact-value assertion, and `weakly_exposed` when the cases pass only `2`
and `3`.

Not seen: an autouse fixture, a module `pytestmark` or a conftest hook that
reaches the case value through `request` (the same limit a list or dict
case value read as call elements already has).

## Call-Row Excerpt

The strong call rows the gate reads carry display text (#8777, #8788). The
text is display only and never feeds a decision:

- A physical line of at most 240 bytes is shown whole (trimmed).
- A longer line is cut to a window of at most 240 bytes that starts up to 60
  bytes before the call name, on character boundaries.
- A call that fits the window is kept whole: the lead shrinks by the exact
  call extent (name through the closing parenthesis, whitespace before `(`
  included), and the start rounds toward the call so a multibyte character
  never costs the call its trailing bytes.
- `...` marks a side only where visible text was cut, never for indentation
  or trailing whitespace alone.

## Test Mapping

- `case_keywords_tests.rs::a_dict_literal_column_reads_as_the_keywords_it_spells`,
  `case_keywords_tests.rs::rows_off_the_boundary_stay_weakly_exposed`,
  `case_keywords_tests.rs::keywords_the_decorator_does_not_fix_stay_undecidable`
  and `case_keywords_tests.rs::the_written_keyword_control_is_exposed`
  (#21647) cover the parametrize keyword column.

- `test_local_literal_tests.rs::a_loop_over_a_literal_display_reads_its_values`,
  `test_local_literal_tests.rs::enumerate_reads_the_index_from_its_start_and_the_item`
  and
  `test_local_literal_tests.rs::a_loop_name_that_is_rebound_or_unreadable_stays_unread`
  (#18201) cover the loop-value reader; fixtures
  `python_guard_body_loop_input` (`weakly_exposed`) and
  `python_guard_body_loop_negative_input` (`exposed`) pin the verdict pair end
  to end.

- `guard_activation::tests::rebinding_scan_leaves_call_arguments_on_assignment_lines_alone`
  and
  `test_local_literal_tests.rs::a_tuple_target_reads_its_column_of_literal_rows`
  (#23254) cover the call-argument reading and the row reader; fixtures
  `python_guard_call_argument_not_rebinding` and
  `python_guard_loop_tuple_rows` (`weakly_exposed`) and their `_control`
  twins, where a test passes the empty word (`exposed`), pin both end to end.

- `analysis::language::python::guard_activation::earlier_exit_tests` (#20142)
  covers each exit form with an input that takes it and one that gets past
  it, exits every input takes, and undecided loop and `match` exits;
  fixtures `python_earlier_loop_return_takes_the_input` (`weakly_exposed`)
  and `python_earlier_loop_return_empty_input` (`exposed`) pin the pair.

- `analysis::language::python::guard_activation::tests` covers condition
  reading, the `or`/`not` fail-open, rebound-parameter detection, and
  bool/numeric equality.
- `analysis::language::python::classify::tests::guarded_arm_*` and the
  `or_guard_*`, `unreadable_strong_call_*`, `rebound_parameter_*`, and
  `bool_numeric_guard_*` cases cover the end-to-end verdicts.
- `analysis::language::python::classify::tests::guarded_field_value_*`
  (#13621) cover a replaced field value inside a guard no input enters
  (`weakly_exposed`, missing `total < 0`) and its entering-input control
  (`exposed`); fixture `python_guarded_field_value_untaken` and its honesty
  corpus row pin the same verdict end to end.
- `analysis::language::python::guarded_statement_tests` (#15970) covers an
  assignment, a call statement, a string assignment and a continuation line
  in an arm no input enters (`weakly_exposed`, missing
  `months >= 1 and diff < 1000`), the entering-input control (`exposed`) and
  the class-body behavior pin, a bracketed rebinding, string text that reads
  like a `return`, and a `raise` in an entered and an unentered arm, through
  `PythonAdapter::analyze_diff`. The honesty corpus case
  `python_guarded_statement_unreached_arm_no_exposed_credit` forbids promoting
  the assignment shape.
- `analysis::language::python::classify::tests::else_arm_*` (including
  `else_text_inside_a_docstring_is_not_an_else_arm` and
  `nested_else_reason_does_not_claim_the_inner_chain_excluded_an_outer_guard_row`)
  cover the else-arm verdicts and reason.
- `analysis::language::python::guard_activation::tests::walk_guards_*` and
  `conditional_expressions_are_not_a_single_comparison` cover the chain walk
  (if/elif reading, no bridging across unrelated headers, loop-else fail-open)
  and the conditional-expression fail-open.

- `analysis::language::python::arm_activation_tests` covers the unreached
  wildcard and literal arms, the controls that reach them, the fail-open
  patterns, and the `.get` default with its table-mutation fail-opens.

- `analysis::language::python::enclosing_exit_tests` (#17965) covers an arm
  behind an exit every input takes, the entering-input controls, an exit two
  levels out, an exit before a loop or `try`, and the exits that do not
  always leave. Fixtures `python_exit_above_guard_weakly_exposed` and
  `python_exit_above_guard_entered_control` pin the pair end to end.

- `analysis::language::python::raising_calls_tests` (#21846) covers calls that
  raise at a guard, an exit and a chain condition, and the ones that keep
  credit: a raise no comparison shows, and a path to the owner no row shows.
  Fixtures
  `python_expected_raise_beside_value_weakly_exposed` and
  `python_expected_raise_beside_entered_control` and their honesty corpus
  rows pin the pair end to end. `tests/python_raising_call_api.rs` runs every
  `raises` form in a test class through the public API.

- `analysis::language::python::handler_entry_tests` (#17965) covers the
  unentered handler and `else` clause, the entering-input controls, the
  conversion spellings that stay undecided, the table-mutation and rebinding
  fail-opens, and every `try` body outside the closed vocabulary. Fixtures
  `python_try_handler_unentered_weakly_exposed` and
  `python_try_handler_entered_control` and their honesty corpus rows pin the
  pair end to end.

- `analysis::language::python::loop_entry_tests` (#17965) covers the
  fall-through return an observed input does and does not reach, and the
  `if` arm inside a loop body no observed element satisfies, its
  entering-element controls, the enumerated, reversed and equality
  spellings, and the fail-open shapes (a statement before the `if`, an
  in-place sequence change, a call/`or`/parameter-bound condition, an
  undecided element kind, the arm's `else`, a non-literal row). Fixtures
  `python_in_loop_if_unentered_weakly_exposed` and
  `python_in_loop_if_entered_control` and their honesty corpus rows pin
  the in-loop pair end to end.

- `analysis::language::python::guard_atoms_tests` covers each understood guard
  form, its positive control, and the fail-open shapes.

- `analysis::language::python::guard_or_len_tests` (#17965) covers a
  top-level `or` as a guard, an early exit and a chain condition, the
  `len(NAME) <op> N` comparisons, the wider `isinstance` classes, and the
  shapes each leaves undecided. Fixtures
  `python_or_guard_unentered_weakly_exposed`,
  `python_or_guard_entered_control`,
  `python_len_guard_unentered_weakly_exposed` and
  `python_len_guard_entered_control` pin the pairs end to end.

- `crates/ripr/tests/python_if_condition_added.rs` (#21599) covers an added
  condition that is false for every observed input, and the controls: an
  input that makes it true, a body of moved old code, an `else` arm and a
  recursive owner. Fixtures `python_added_condition_never_true` and
  `python_added_condition_true_control` pin the pair end to end.

## Implementation Mapping

- `crates/ripr/src/analysis/language/python/guard_atoms.rs` owns the
  understood non-comparison guard forms the exclusion reader evaluates.

- `crates/ripr/src/analysis/language/python/arm_activation.rs` owns the
  `match` arm and `.get` default exclusion, chained after the guard rule in
  `classify.rs`.
- `crates/ripr/src/analysis/language/python/handler_entry.rs` owns the
  `except` handler and `try ... else` entry reading, chained last.
- `crates/ripr/src/analysis/language/python/added_condition.rs` owns the
  added-header reading; `python.rs` supplies the all-new-arm fact from the
  diff.
- `crates/ripr/src/analysis/language/python/guard_activation.rs` owns the
  guard reading, row exclusion, and fail-open shapes.
- `crates/ripr/src/analysis/language/python/boundary.rs::strong_owner_call_rows_with_gaps`
  supplies the strong rows and the unbound-call flag the gate refuses on.
- `crates/ripr/src/analysis/language/python/classify.rs` engages the gate
  for `return_value` and `field_construction` (#13621) probes with new-side
  source, and for the other statement shapes of a function or method body
  (#15970), walking from the opening line of a wrapped statement.

## Metrics

Report the count of Python return-value findings the gate downgrades per
run; the fixture set carries the expected counts. A false downgrade (a
fixture reading `weakly_exposed` whose observed input enters the arm) is a
release-blocking honesty defect, not a workload measurement.
