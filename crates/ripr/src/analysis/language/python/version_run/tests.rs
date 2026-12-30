//! What the interpreter answers, beside what Python answers.

use super::super::module_parse::parse_module_shared;
use super::{Module, Run};
use rustpython_parser::ast::Mod;
use std::path::Path;

/// The module every row's function `f` stands in.
const MODULE: &str = "import math\n\nLIMIT = 5\nSHARED = [1]\nRATES = {'a': 1, 'b': 2}\nROWS = {'a': [1]}\n\n\ndef helper(value, by=10):\n    return value * by\n\n\ndef same(value):\n    return value\n\n\ndef f():\n";

/// Expressions and their `repr`, printed by Python 3.13.
const EXPRESSIONS: &[(&str, &str)] = &[
    ("1 + 2 * 3", "7"),
    ("7 // -2", "-4"),
    ("-7 % 3", "2"),
    ("7 % -3", "-2"),
    ("-7 // 2", "-4"),
    ("2 ** 10", "1024"),
    ("7 / 2", "3.5"),
    ("1 / 4 + 1", "1.25"),
    ("True + 1", "2"),
    ("0.5 * 4", "2.0"),
    (r#""ab" * 3"#, "'ababab'"),
    (r#""a" + "b""#, "'ab'"),
    ("[1] + [2]", "[1, 2]"),
    ("(1,) + (2, 3)", "(1, 2, 3)"),
    ("1 == 1.0", "True"),
    (r#""a" == 1"#, "False"),
    ("[1, 2] == (1, 2)", "False"),
    (r#"{"a": 1} == {"a": 1.0}"#, "True"),
    ("1 < 2 < 2", "False"),
    ("1 < 2 <= 2", "True"),
    (r#""a" < "B""#, "False"),
    (r#""b" in "abc""#, "True"),
    ("2 in {1, 2}", "True"),
    ("3 not in [1, 2]", "True"),
    (r#""k" in {"k": None}"#, "True"),
    ("None is None", "True"),
    ("0 is False", "False"),
    (r#""" or "x""#, "'x'"),
    ("0 and 1", "0"),
    ("not []", "True"),
    (r#""abc"[1]"#, "'b'"),
    (r#""abc"[-1]"#, "'c'"),
    (r#""abcdef"[1:-1]"#, "'bcde'"),
    (r#""abcdef"[-3:]"#, "'def'"),
    (r#""abc"[5:]"#, "''"),
    (r#""abc"[::-1]"#, "'cba'"),
    ("[1, 2, 3][:2]", "[1, 2]"),
    (r#"{"a": 1}["a"]"#, "1"),
    (r#"len("abc")"#, "3"),
    (r#"len({"a": 1})"#, "1"),
    ("str(1.0)", "'1.0'"),
    ("str(None)", "'None'"),
    ("str([1, 2])", "'[1, 2]'"),
    (r#"bool("")"#, "False"),
    ("abs(-3)", "3"),
    (r#"int(" 12 ")"#, "12"),
    (r#"int("-7")"#, "-7"),
    ("int(3.9)", "3"),
    ("int(-3.9)", "-3"),
    (r#"float("1.5")"#, "1.5"),
    ("round(2.6)", "3"),
    ("min(3, 1, 2)", "1"),
    ("max([1, 3, 2])", "3"),
    ("sum([1, 2, 3])", "6"),
    ("sorted([3, 1, 2])", "[1, 2, 3]"),
    (r#"max(["a", "bbb", "ccc"], key=len)"#, "'bbb'"),
    (r#"min(["bb", "a", "c"], key=len)"#, "'a'"),
    (
        r#"sorted(["bb", "a", "cc"], key=len, reverse=True)"#,
        "['bb', 'cc', 'a']",
    ),
    ("sorted([1, 3, 2], reverse=True)", "[3, 2, 1]"),
    (
        "sorted([(1, 2), (0, 3)], key=lambda pair: pair[1])",
        "[(1, 2), (0, 3)]",
    ),
    ("max([], default=0)", "0"),
    ("max([4], default=0)", "4"),
    ("min((n for n in [3, -5] if n > 0), default=None)", "3"),
    ("max(1, -3, key=abs)", "-3"),
    ("sorted([2, 1], key=None)", "[1, 2]"),
    (r#"list("ab")"#, "['a', 'b']"),
    ("tuple([1, 2])", "(1, 2)"),
    (r#"any([0, "", 3])"#, "True"),
    ("all([])", "True"),
    ("isinstance(True, int)", "True"),
    (r#"isinstance("a", (int, str))"#, "True"),
    (r#"["it's"]"#, r#"["it's"]"#),
    ("math.floor(-2.5)", "-3"),
    ("math.floor(True)", "1"),
    ("math.ceil(2.1)", "3"),
    ("math.trunc(-2.9)", "-2"),
    ("math.fabs(-2)", "2.0"),
    ("math.sqrt(9)", "3.0"),
    (r#"f"{1!r}{'a'!s}""#, "'1a'"),
    (r#""aB c".lower()"#, "'ab c'"),
    (r#""aB".upper()"#, "'AB'"),
    (r#""hELLO wORLD".capitalize()"#, "'Hello world'"),
    (r#"" a ".strip()"#, "'a'"),
    (r#""xxaxx".strip("x")"#, "'a'"),
    (r#""xxaxx".lstrip("x")"#, "'axx'"),
    (r#""abc".removeprefix("ab")"#, "'c'"),
    (r#""abc".removesuffix("bc")"#, "'a'"),
    (r#""abc".startswith(("x", "ab"))"#, "True"),
    (r#""abc".endswith("bc")"#, "True"),
    (r#""a-b-c".replace("-", "")"#, "'abc'"),
    (r#"" a  b ".split()"#, "['a', 'b']"),
    (r#""a,b,,c".split(",")"#, "['a', 'b', '', 'c']"),
    (r#""a,b,c".split(",", 1)"#, "['a', 'b,c']"),
    (r#""a:b:c".partition(":")"#, "('a', ':', 'b:c')"),
    (r#""a:b:c".rpartition(":")"#, "('a:b', ':', 'c')"),
    (r#""abc".rpartition(":")"#, "('', '', 'abc')"),
    (r#""-".join(["a", "b"])"#, "'a-b'"),
    (r#""abcabc".find("c")"#, "2"),
    (r#""abcabc".rfind("c")"#, "5"),
    (r#""abc".find("z")"#, "-1"),
    (r#""banana".count("an")"#, "2"),
    (r#""12".isdigit()"#, "True"),
    (r#""".isalpha()"#, "False"),
    (r#""7".zfill(3)"#, "'007'"),
    (r#"{"a": 1}.get("b")"#, "None"),
    (r#"{"a": 1}.get("b", 2)"#, "2"),
    (r#"f"{1 + 1}-{'x'}""#, "'2-x'"),
    (r#""a" if 1 > 2 else "b""#, "'b'"),
    (r#""aaa".replace("a", "b", 1)"#, "'baa'"),
    (r#""aaa".replace("a", "b", 0)"#, "'aaa'"),
    (r#""aaa".replace("a", "b", -1)"#, "'bbb'"),
    ("sum([1, 2], 3)", "6"),
    ("round(2.567, 1)", "2.6"),
    ("round(2.675, 2)", "2.67"),
    ("round(7, 2)", "7"),
    ("round(-1.05, 1)", "-1.1"),
    ("list(range(3))", "[0, 1, 2]"),
    ("list(range(0, 7, 3))", "[0, 3, 6]"),
    ("list(range(3, 0, -1))", "[3, 2, 1]"),
    ("sum(range(5))", "10"),
    ("max(range(5))", "4"),
    ("[x * 2 for x in [1, 2, 3] if x > 1]", "[4, 6]"),
    (
        "[x + y for x in (1, 2) for y in (10, 20)]",
        "[11, 21, 12, 22]",
    ),
    (r#"[c for c in "ab"]"#, "['a', 'b']"),
    (r#"[k for k in {"a": 1}]"#, "['a']"),
    ("any(x > 0 for x in [0, 1])", "True"),
    ("all(x > 0 for x in [0, 1])", "False"),
    ("sum(x * x for x in range(4))", "14"),
    (r#""-".join(str(x) for x in (1, 2))"#, "'1-2'"),
    ("sorted(-x for x in [1, 2])", "[-2, -1]"),
    ("[(a, b) for a, b in [(1, 2)]]", "[(1, 2)]"),
    (r#"f"{1.5:.1f}""#, "'1.5'"),
    (r#"f"{1.25:.3g}""#, "'1.25'"),
    (r#"f"{1.25:.2f}""#, "'1.25'"),
    (r#"f"{100.0:.3g}""#, "'100'"),
    (r#"f"{0.00012345:.2g}""#, "'0.00012'"),
    (r#"f"{3:.2f}""#, "'3.00'"),
    (r#"f"{-0.001:.2f}""#, "'-0.00'"),
    (r#"f"{7:03d}""#, "'007'"),
    (r#"f"{-7:03d}""#, "'-07'"),
    (r#"f"{7:3}""#, "'  7'"),
    (r#"f"{1234567:,}""#, "'1,234,567'"),
    (r#"f"{-1234567:,}""#, "'-1,234,567'"),
    (r#"f"{1234.5:,.2f}""#, "'1,234.50'"),
    (r#"f"{123:,}""#, "'123'"),
    (r#"f"{2.5:8.1f}""#, "'     2.5'"),
    (r#"f"{2.5:08.1f}""#, "'000002.5'"),
    (r#"f"{0.1:f}""#, "'0.100000'"),
    (r#"f"{9.999:.2f}""#, "'10.00'"),
    (r#"f"{0.9999:.2g}""#, "'1'"),
    ("6 & 3", "2"),
    ("6 | 3", "7"),
    ("6 ^ 3", "5"),
    ("-6 >> 1", "-3"),
    ("3 << 4", "48"),
    ("~5", "-6"),
    ("True & False", "False"),
    ("True | 1", "1"),
    ("-1 & 0xff", "255"),
    ("{'a': 1, **{'b': 2, 'a': 3}}", "{'a': 3, 'b': 2}"),
    ("{**{}}", "{}"),
    ("{'a': 1} | {'a': 2, 'c': 3}", "{'a': 2, 'c': 3}"),
    ("dict([('a', 1), ('a', 2)])", "{'a': 2}"),
    ("dict(zip('ab', [1, 2]))", "{'a': 1, 'b': 2}"),
    ("dict({'a': 1})", "{'a': 1}"),
    ("dict()", "{}"),
    ("{k: v * 2 for k, v in {'a': 1}.items()}", "{'a': 2}"),
    ("{len(w): w for w in ['a', 'b', 'cc']}", "{1: 'b', 2: 'cc'}"),
    ("{'a': 1}.copy()", "{'a': 1}"),
    ("len(set([1, 1, 2]))", "2"),
    ("len({1, True, 1.0})", "1"),
    ("sorted(set('baab'))", "['a', 'b']"),
    ("sorted({3, 1} | {2})", "[1, 2, 3]"),
    ("sorted({3, 1} - {1})", "[3]"),
    ("sorted({3, 1} & {1, 4})", "[1]"),
    ("sorted({3, 1} ^ {1, 4})", "[3, 4]"),
    ("{1, 2} == {2, 1}", "True"),
    ("{1} == [1]", "False"),
    ("{1} < {1, 2}", "True"),
    ("{1, 2} <= {1, 2}", "True"),
    ("{1, 2} > {1, 2}", "False"),
    ("{1, 2} >= {2}", "True"),
    ("{1, 2}.isdisjoint([3])", "True"),
    ("{1}.issubset({1, 2})", "True"),
    ("{1}.issuperset({1, 2})", "False"),
    ("sorted({1}.union([2, 1]))", "[1, 2]"),
    ("sorted({1, 2}.difference((1,)))", "[2]"),
    ("sum({1, 2, 2})", "3"),
    ("max({1, 5})", "5"),
    ("any({0})", "False"),
    ("sorted({1, 2}, reverse=True)", "[2, 1]"),
    ("'a' in set('abc')", "True"),
    ("isinstance({1}, set)", "True"),
    ("len({n % 2 for n in range(5)})", "2"),
    ("bool(set())", "False"),
    ("sorted(set({'a': 1}))", "['a']"),
    ("'ab cd'.title()", "'Ab Cd'"),
    ("'aB'.swapcase()", "'Ab'"),
    ("'a'.ljust(3) + '|'", "'a  |'"),
    ("'a\\nb'.splitlines()", "['a', 'b']"),
    ("'a.b.c'.rsplit('.', 1)", "['a.b', 'c']"),
];

/// Expressions that raise, or that Python decides by more than the model has.
const UNREAD_EXPRESSIONS: &[&str] = &[
    "1 / 0",
    "1 // 0",
    r#""abc"[5]"#,
    r#"{"a": 1}["b"]"#,
    "[1] in {1, 2}",
    "1 in {1, [2]}",
    "([1],) in {1: 2}",
    "{1: 2}.get([1])",
    r#"1 < "a""#,
    r#""a" + 1"#,
    r#"int("x")"#,
    r#"int("1__0")"#,
    "round(2.5)",
    "round(2.5, 0)",
    "round(0.125, 2)",
    r#""é".upper()"#,
    "(x for x in [1])",
    "range(3)",
    "len(range(3))",
    "bool(x for x in [])",
    "[1 / x for x in [0]]",
    "[x for x in 3]",
    "range(0, 3, 0)",
    "(lambda: 1)()",
    r#"print("a")"#,
    "unknown",
    "unknown()",
    r#""a".encode()"#,
    r#"f"{0.125:.2f}""#,
    r#"f"{'a':>5}""#,
    r#"f"{True:d}""#,
    r#"f"{1000:09,}""#,
    r#"f"{1e20:.3g}""#,
    r#"f"{12345.0:.3g}""#,
    r#""%s" % 1"#,
    r#"f"{'\x01'!r}""#,
    r#""\x7f""#,
    "2 ** 1000",
    r#""a" * 100000"#,
    r#""a" is "a""#,
    r#"float("inf")"#,
    "[1, 2, 3][::2]",
    "math.sqrt(-1)",
    "math.floor(1e300)",
    "math.pi",
    "list({1, 2})",
    "[n for n in {1, 2}]",
    "{1, 2}",
    "str({1})",
    "tuple(set('ab'))",
    "sorted({(1, 2), (1, 1)}, key=len)",
    "{[1]: 2}",
    "{[1]}",
    "set([[1]])",
    "[1] in {1}",
    "dict(['ab'])",
    "dict(a=1)",
    "1 << 200",
    "1 << -1",
    "~True",
    "1.5 & 1",
    "{1} + {2}",
    "'ab'.index('c')",
    "'é'.title()",
];

/// Function bodies and the `repr` of what they return, printed by Python 3.13.
const BODIES: &[(&str, &str)] = &[
    (
        "text = \" a \".strip()\nif text:\n    return text + \"!\"\nreturn None",
        "'a!'",
    ),
    ("a, b = (1, 2)\na += b\nreturn a", "3"),
    ("total: int = 3\npass\nreturn helper(total, by=2)", "6"),
    ("return helper(4)", "40"),
    ("return LIMIT + 1", "6"),
    ("return RATES['b'] + RATES.get('c', 5)", "7"),
    ("return int('1_000'), int('-1_0')", "(1000, -10)"),
    ("return {**RATES, 'a': 5}", "{'a': 5, 'b': 2}"),
    ("return {'a': 5, **RATES}", "{'a': 1, 'b': 2}"),
    ("return {'a': 5, 'a': 6}", "{'a': 6}"),
    (
        "return sorted(RATES), 'a' in RATES, len(RATES)",
        "(['a', 'b'], True, 2)",
    ),
    (
        "out = 0\nfor name in RATES:\n    out += RATES[name]\nreturn out",
        "3",
    ),
    ("return [k * v for k, v in RATES.items()]", "['a', 'bb']"),
    (r#""""Say.""""#, "None"),
    ("a = b = 2\nreturn a * b", "4"),
    // Loops.
    ("for x in [1]:\n    return x\nreturn 2", "1"),
    ("while False:\n    pass\nreturn 1", "1"),
    (
        "total = 0\nfor x in (1, 2, 3):\n    total += x\nreturn total",
        "6",
    ),
    (
        "total = 0\nfor at in range(5):\n    if at == 1:\n        continue\n    if at == 4:\n        break\n    total += at\nreturn (total, at)",
        "(5, 4)",
    ),
    (
        "for x in []:\n    pass\nelse:\n    return \"none\"\nreturn \"some\"",
        "'none'",
    ),
    (
        "for x in [1]:\n    break\nelse:\n    return \"none\"\nreturn \"some\"",
        "'some'",
    ),
    (
        "text = \"\"\nfor letter in \"abc\":\n    text = letter + text\nreturn text",
        "'cba'",
    ),
    (
        "keys = \"\"\nfor key, value in {\"a\": 1, \"b\": 2}.items():\n    keys += key * value\nreturn keys",
        "'abb'",
    ),
    (
        "out = \"\"\nfor at, letter in enumerate(\"ab\", 1):\n    out += letter * at\nreturn out",
        "'abb'",
    ),
    ("return list(enumerate([5]))", "[(0, 5)]"),
    (
        "held = {\"a\": 1, \"b\": 2}\nreturn (sum(held.values()), sorted(held.keys()))",
        "(3, ['a', 'b'])",
    ),
    (
        "return list(zip([1, 2, 3], \"ab\"))",
        "[(1, 'a'), (2, 'b')]",
    ),
    ("return list(reversed(range(3)))", "[2, 1, 0]"),
    (
        "n = 10\nsteps = 0\nwhile n > 1:\n    n = n // 2 if n % 2 == 0 else 3 * n + 1\n    steps += 1\nreturn steps",
        "6",
    ),
    (
        "while True:\n    if LIMIT == 5:\n        break\nelse:\n    return 1\nreturn 2",
        "2",
    ),
    ("helper(1)\nreturn 1", "1"),
    // Lists and dicts the function owns.
    ("items = [1]\nitems += [2]\nreturn items", "[1, 2]"),
    ("items = [1]\nitems.append(2)\nreturn items", "[1, 2]"),
    (
        "items = []\nitems.extend(\"ab\")\nitems.append(items[0])\nreturn items",
        "['a', 'b', 'a']",
    ),
    (
        "items = [3, 1, 2]\nitems.sort()\nitems.reverse()\nreturn items",
        "[3, 2, 1]",
    ),
    (
        "items = [1, 2]\nitems[-1] = 5\nitems[0] += 1\nreturn items",
        "[2, 5]",
    ),
    (
        "held = {}\nfor letter in \"aba\":\n    held[letter] = held.get(letter, 0) + 1\nreturn held",
        "{'a': 2, 'b': 1}",
    ),
    (
        "held = {\"a\": 1}\nheld[\"a\"] += 2\nreturn held[\"a\"]",
        "3",
    ),
    (
        "rows = []\nfor at in range(2):\n    row = [at]\n    rows.append(row + [9])\n    row.append(7)\nreturn rows",
        "[[0, 9], [1, 9]]",
    ),
    (
        "a, b = [], []\na.append(1)\nb.append(2)\nreturn a + b",
        "[1, 2]",
    ),
    (
        "parts = \"a b\".split()\nparts.append(\"c\")\nreturn \"-\".join(parts)",
        "'a-b-c'",
    ),
    ("try:\n    return 1\nexcept ValueError:\n    return 2", "1"),
    (
        "try:\n    return int('x')\nexcept ValueError:\n    return 2",
        "2",
    ),
    (
        "try:\n    return int('1.5')\nexcept (TypeError, ValueError):\n    return 2",
        "2",
    ),
    (
        "try:\n    return int(None)\nexcept TypeError:\n    return 2",
        "2",
    ),
    (
        "try:\n    return float('abc')\nexcept Exception:\n    return 2",
        "2",
    ),
    (
        "try:\n    return {'a': 1}['b']\nexcept LookupError:\n    return 2",
        "2",
    ),
    (
        "try:\n    return [1][1]\nexcept KeyError:\n    return 2\nexcept IndexError:\n    return 3",
        "3",
    ),
    ("try:\n    return 'ab'[-3]\nexcept:\n    return 2", "2"),
    (
        "try:\n    n = 1 / 0\nexcept ZeroDivisionError as error:\n    n = 9\nelse:\n    n += 1\nreturn n",
        "9",
    ),
    (
        "try:\n    n = 1\nexcept ZeroDivisionError:\n    n = 9\nelse:\n    n += 1\nfinally:\n    n *= 5\nreturn n",
        "10",
    ),
    ("try:\n    return 1\nfinally:\n    return 2", "2"),
    (
        "try:\n    try:\n        return 5 % 0\n    except KeyError:\n        return 1\nexcept ArithmeticError:\n    return 2",
        "2",
    ),
    (
        "try:\n    try:\n        raise KeyError('a')\n    except KeyError:\n        raise\nexcept KeyError:\n    return 2",
        "2",
    ),
    (
        "try:\n    try:\n        raise KeyError('a')\n    except KeyError as error:\n        raise ValueError('b') from error\nexcept ValueError:\n    return 2",
        "2",
    ),
    (
        "out = []\nfor text in ['1', 'x', '3']:\n    try:\n        out.append(int(text))\n    except ValueError:\n        continue\nreturn out",
        "[1, 3]",
    ),
    (
        "try:\n    assert LIMIT == 6, 'no'\nexcept AssertionError:\n    return 2",
        "2",
    ),
    ("assert LIMIT == 5\nreturn 1", "1"),
    (
        "items = [1, 2]\ntry:\n    for item in items:\n        item / 0\nexcept ZeroDivisionError:\n    items.append(3)\nreturn items",
        "[1, 2, 3]",
    ),
    (
        "try:\n    return helper(1 // 0)\nexcept ZeroDivisionError:\n    return 2",
        "2",
    ),
    (
        "seen = set()\nout = []\nfor letter in 'abca':\n    if letter in seen:\n        continue\n    seen.add(letter)\n    out.append(letter)\nreturn (out, len(seen))",
        "(['a', 'b', 'c'], 3)",
    ),
    (
        "seen = {1, 2}\nseen.discard(1)\nseen.discard(7)\nseen.update([4, 2])\nreturn sorted(seen)",
        "[2, 4]",
    ),
    (
        "held = {'a': 1}\nheld.update({'b': 2})\nheld.setdefault('a', 9)\nheld.setdefault('c', 3)\nreturn held",
        "{'a': 1, 'b': 2, 'c': 3}",
    ),
    (
        "held = {}\nfor word in ['a', 'bb', 'c']:\n    held[len(word)] = held.get(len(word), '') + word\nreturn held",
        "{1: 'ac', 2: 'bb'}",
    ),
];

const UNREAD_BODIES: &[&str] = &[
    // Runs that do not end, or would hold too much.
    "while True:\n    pass\nreturn 1",
    "text = \"ab\"\nfor _ in range(60):\n    text += text\nreturn len(text)",
    "held = [1]\nfor _ in range(60):\n    held = [held, held]\nreturn len(held)",
    "for x in range(100000):\n    pass\nreturn x",
    // The loop's list changes under it, or its generator reads a later value.
    "items = [1, 2]\nfor x in items:\n    if x == 1:\n        items.append(3)\nreturn items",
    "k = 1\nout = 0\nfor x in (y * k for y in [1, 2]):\n    k += 1\n    out += x\nreturn out",
    "return list(reversed(enumerate([1])))",
    "return {1: 2}.items()",
    // Another name may hold the same list.
    "items = [1]\nother = items\nitems.append(2)\nreturn other",
    "items = other = [1]\nitems.append(2)\nreturn other",
    "items = [1]\nheld = [items]\nitems.append(2)\nreturn held",
    "items = [1]\nheld = []\nheld.append(items)\nitems.append(2)\nreturn held",
    "items = [1]\nheld = {}\nheld[\"a\"] = items\nitems.append(2)\nreturn held",
    "items = [1]\nother = items or [2]\nitems.append(2)\nreturn other",
    "items = [1]\nother = same(items)\nitems.append(2)\nreturn other",
    "items = [1]\nother = max(items, [0])\nitems.append(2)\nreturn other",
    "items = [1]\nother = {}.get(\"a\", items)\nitems.append(2)\nreturn other",
    "items = [1]\nfor other in [items]:\n    items.append(2)\nreturn other",
    "rows = [[1]]\nfor row in rows:\n    row.append(2)\nreturn rows",
    "rows = [[1]]\nrows[0].append(2)\nreturn rows",
    "SHARED.append(2)\nreturn SHARED",
    "items = SHARED\nitems += [2]\nreturn items",
    "items = [1]\nitems.pop()\nreturn items",
    "if LIMIT > 9:\n    late = 1\nreturn late",
    "LIMIT = LIMIT + 1\nreturn LIMIT",
    "global LIMIT\nreturn LIMIT",
    "raise ValueError()",
    "a, b = (1, 2, 3)\nreturn a",
    "return helper(1, 2, 3)",
    "return helper(1, value=1)",
    "return helper(1, other=1)",
    "return f()",
    "seen = {1}\nother = seen\nseen.add(2)\nreturn len(other)",
    "def g():\n    pass\nreturn 1",
    "items = [1]\ntry:\n    return items\nfinally:\n    items.append(2)",
    "try:\n    int('x')\nexcept ValueError as error:\n    return str(error)",
    "error = 1\ntry:\n    int('x')\nexcept ValueError as error:\n    pass\nreturn error",
    "try:\n    raise OSError(2, 'x')\nexcept ValueError:\n    return 1",
    "try:\n    unknown()\nexcept Exception:\n    return 1",
    "ValueError = KeyError\ntry:\n    int('x')\nexcept ValueError:\n    return 1",
    "seen = {1}\nseen.remove(1)\nreturn len(seen)",
    "return SHARED[4]",
    "return ROWS['a']",
    "RATES['a'] = 3\nreturn RATES['a']",
    "RATES.pop('a')\nreturn RATES['a']",
    "rates = RATES\nreturn rates['a']",
    "assert LIMIT == 6\nreturn 1",
    "seen = {1}\nseen |= {2}\nreturn len(seen)",
];

/// The `repr` of what `f` returns, when the interpreter runs `body`.
fn answer(body: &str) -> Option<String> {
    let mut source = MODULE.to_string();
    for line in body.lines() {
        source.push_str(&format!("    {line}\n"));
    }
    let tree = parse_module_shared(Path::new("m.py"), &source).ok()?;
    let Mod::Module(tree) = tree.as_ref() else {
        return None;
    };
    let module = Module::read(&source, &tree.body);
    Run::new(&module).call("f", Vec::new(), Vec::new())?.repr()
}

fn wrong<'r>(rows: impl IntoIterator<Item = (String, Option<&'r str>)>) -> Vec<String> {
    rows.into_iter()
        .filter_map(|(body, wanted)| {
            let answered = answer(&body);
            (answered.as_deref() != wanted).then(|| format!("{body}: {answered:?}"))
        })
        .collect()
}

#[test]
fn an_expression_has_pythons_value() {
    let rows = EXPRESSIONS
        .iter()
        .map(|(text, value)| (format!("return {text}"), Some(*value)));
    assert_eq!(wrong(rows), Vec::<String>::new());
}

#[test]
fn an_expression_outside_the_model_has_no_value() {
    let rows = UNREAD_EXPRESSIONS
        .iter()
        .map(|text| (format!("return {text}"), None));
    assert_eq!(wrong(rows), Vec::<String>::new());
}

#[test]
fn a_body_returns_what_python_returns() {
    let rows = BODIES
        .iter()
        .map(|(body, value)| (body.to_string(), Some(*value)));
    assert_eq!(wrong(rows), Vec::<String>::new());
}

#[test]
fn a_body_outside_the_model_returns_nothing() {
    let rows = UNREAD_BODIES.iter().map(|body| (body.to_string(), None));
    assert_eq!(wrong(rows), Vec::<String>::new());
}
