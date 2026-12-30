#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Edits that no related call notices, and the calls that would.

use crate::analysis::language::python::classify::{
    PythonNoBehaviorContext, classify_change_with_context,
};
use crate::analysis::language::python::module_value::ForeignWrites;
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

/// The finding for the edit `old` to `new` of the one line of `source` that
/// holds `EDIT`.
pub(in super::super) fn finding(
    source: &str,
    old: &str,
    new: &str,
    tests: &str,
) -> Result<Finding, String> {
    finding_beside("", source, old, new, tests)
}

/// [`finding`] with another module of the text `other`.
fn finding_beside(
    other: &str,
    source: &str,
    old: &str,
    new: &str,
    tests: &str,
) -> Result<Finding, String> {
    let (file, test_file) = (Path::new("src/m.py"), Path::new("tests/test_m.py"));
    let at = source
        .lines()
        .position(|line| line.contains("EDIT"))
        .ok_or("the source must hold the edited line")?;
    let template = source.lines().nth(at).ok_or("the edited line")?;
    let (old_line, new_line) = (template.replace("EDIT", old), template.replace("EDIT", new));
    let source = source.replace("EDIT", new);
    let mut owners = extract_owners(file, &source);
    let writes = ForeignWrites::scan(
        file,
        [(Path::new("src/other.py"), other), (file, source.as_str())].into_iter(),
        false,
    );
    for module in owners.iter_mut().filter(|owner| owner.is_module_owner()) {
        module.foreign_writes = writes.clone();
    }
    classify_change_with_context(
        file,
        at + 1,
        &new_line,
        Some(&old_line),
        &owners,
        &extract_tests(test_file, tests),
        PythonNoBehaviorContext {
            sole_line_replacement: true,
            ..Default::default()
        },
        Some(&source),
    )
    .ok_or_else(|| format!("{old} -> {new} must produce a finding"))
}

/// One test that holds `body`.
fn test_of(body: &str) -> String {
    let body: String = body.lines().map(|line| format!("    {line}\n")).collect();
    format!("from src.m import f\n\n\ndef test_f():\n{body}")
}

/// The rows whose class is not `wanted`.
fn other_than(
    wanted: ExposureClass,
    rows: &[(&str, &str, &str, &str)],
) -> Result<Vec<String>, String> {
    let mut wrong = Vec::new();
    for (source, old, new, body) in rows {
        let class = finding(source, old, new, &test_of(body))?.class;
        if class != wanted {
            wrong.push(format!("{old} -> {new} with {body}: {class:?}"));
        }
    }
    Ok(wrong)
}

const RETURN: &str = "def f(n):\n    return EDIT\n";
const LOCAL: &str = "def f(n):\n    text = EDIT\n    return text + \"!\"\n";

const TWO: &str = "def f(n, flag=True):\n    return EDIT\n";
const DEFAULT: &str = "def f(n, limit=EDIT):\n    return n > limit\n";
const FALLBACK: &str =
    "def f(n):\n    try:\n        return int(n)\n    except ValueError:\n        return EDIT\n";
const SEEN: &str = "def f(n):\n    seen = set()\n    out = []\n    for x in n:\n        if x in seen:\n            EDIT\n        seen.add(x)\n        out.append(x)\n    return out\n";

/// Each edit with a call that gets one value from both lines, and a call that
/// gets two.
const PAIRS: &[(&str, &str, &str, &str, &str)] = &[
    (
        RETURN,
        "n.replace(\"a\", \"b\")",
        "n.replace(\"a\", \"b\", 1)",
        "f(\"ca\") == \"cb\"",
        "f(\"aa\") == \"bb\"",
    ),
    (
        RETURN,
        "n.split(\",\")",
        "n.split(\",\", 1)",
        "f(\"a,b\") == [\"a\", \"b\"]",
        "f(\"a,b,c\") == [\"a\", \"b\", \"c\"]",
    ),
    (RETURN, "max(n, 0)", "max(n, 1)", "f(5) == 5", "f(0) == 0"),
    (
        RETURN,
        "min(n, 100)",
        "min(n, 99)",
        "f(5) == 5",
        "f(500) == 100",
    ),
    (
        RETURN,
        "n[:10]",
        "n[:9]",
        "f(\"abc\") == \"abc\"",
        "f(\"abcdefghij\") == \"abcdefghij\"",
    ),
    (RETURN, "abs(n)", "n", "f(4) == 4", "f(-4) == 4"),
    (
        RETURN,
        "n.lower()",
        "n",
        "f(\"ab\") == \"ab\"",
        "f(\"AB\") == \"ab\"",
    ),
    (
        RETURN,
        "\",\".join(n)",
        "\";\".join(n)",
        "f([\"a\"]) == \"a\"",
        "f([\"a\", \"b\"]) == \"a,b\"",
    ),
    (RETURN, "n ** 2", "n ** 3", "f(1) == 1", "f(2) == 4"),
    // A comparison whose operand is computed (#21365).
    (
        RETURN,
        "(n) > 9",
        "(n) >= 9",
        "f(3) is False",
        "f(9) is False",
    ),
    (
        RETURN,
        "n + 1 > 9",
        "n + 1 >= 9",
        "f(3) is False",
        "f(8) is False",
    ),
    (
        RETURN,
        "n * n < 9",
        "n * n <= 9",
        "f(5) is False",
        "f(-3) is False",
    ),
    (
        RETURN,
        "len(n) > 2",
        "len(n) >= 2",
        "f(\"a\") is False",
        "f(\"ab\") is False",
    ),
    // A condition with `and` or `or`, and a changed default.
    (
        TWO,
        "n > 9 and flag",
        "n >= 9 and flag",
        "f(3) is False",
        "f(9) is False",
    ),
    (
        TWO,
        "n > 9 and flag",
        "n > 9 or flag",
        "f(3, False) is False",
        "f(3) is False",
    ),
    (
        TWO,
        "n > 9 or not flag",
        "n >= 9 or not flag",
        "f(3) is False",
        "f(9) is False",
    ),
    (DEFAULT, "9", "8", "f(3) is False", "f(9) is False"),
    (
        RETURN,
        "{\"a\": 1, \"b\": 2}[n]",
        "{\"a\": 1, \"b\": 3}[n]",
        "f(\"a\") == 1",
        "f(\"b\") == 2",
    ),
    (
        LOCAL,
        "n.strip()",
        "n.lstrip()",
        "f(\" a\") == \"a!\"",
        "f(\"a \") == \"a!\"",
    ),
    // Bits, sets, merged dicts, padded text and caught errors.
    (RETURN, "n & 15", "n & 255", "f(3) == 3", "f(18) == 2"),
    (
        RETURN,
        "len(set(n))",
        "len(list(n))",
        "f([1, 2]) == 2",
        "f([1, 1]) == 1",
    ),
    (
        RETURN,
        "{**{\"a\": 1}, **n}",
        "{**n, **{\"a\": 1}}",
        "f({\"b\": 2}) == {\"a\": 1, \"b\": 2}",
        "f({\"a\": 2}) == {\"a\": 2}",
    ),
    (
        RETURN,
        "n.ljust(3)",
        "n.rjust(3)",
        "f(\"abc\") == \"abc\"",
        "f(\"a\") == \"a  \"",
    ),
    (FALLBACK, "0", "1", "f(\"3\") == 3", "f(\"x\") == 0"),
    // The input that tells them apart needs `None`, or a key both dicts have.
    (
        RETURN,
        "n if n is not None else 1",
        "n if n is not None else 2",
        "f(5) == 5",
        "f(None) == 1",
    ),
    (
        TWO,
        "{**n, **flag}",
        "{**flag, **n}",
        "f({\"a\": 1}, {\"b\": 2}) == {\"a\": 1, \"b\": 2}",
        "f({\"a\": 1}, {\"a\": 2}) == {\"a\": 2}",
    ),
    (
        SEEN,
        "continue",
        "break",
        "f([1, 2, 1]) == [1, 2]",
        "f([1, 1, 2]) == [1, 2]",
    ),
];

#[test]
fn an_edit_every_call_answers_alike_earns_no_credit() -> Result<(), String> {
    let rows: Vec<(&str, &str, &str, String)> = PAIRS
        .iter()
        .map(|(source, old, new, alike, _)| (*source, *old, *new, format!("assert {alike}")))
        .collect();
    let rows: Vec<_> = rows
        .iter()
        .map(|(source, old, new, body)| (*source, *old, *new, body.as_str()))
        .collect();
    assert_eq!(
        other_than(ExposureClass::WeaklyExposed, &rows)?,
        Vec::<String>::new()
    );
    Ok(())
}

#[test]
fn one_call_with_two_answers_keeps_the_credit() -> Result<(), String> {
    let rows: Vec<(&str, &str, &str, String)> = PAIRS
        .iter()
        .map(|(source, old, new, alike, apart)| {
            (
                *source,
                *old,
                *new,
                format!("assert {alike}\nassert {apart}"),
            )
        })
        .collect();
    let rows: Vec<_> = rows
        .iter()
        .map(|(source, old, new, body)| (*source, *old, *new, body.as_str()))
        .collect();
    assert_eq!(
        other_than(ExposureClass::Exposed, &rows)?,
        Vec::<String>::new()
    );
    Ok(())
}

/// Every call has one value on both lines as far as the reading goes, but
/// something it does not read may tell them apart.
#[test]
fn a_test_it_cannot_read_whole_keeps_the_credit() -> Result<(), String> {
    let clamp = ("max(n, 0)", "max(n, 1)");
    let rows: Vec<(&str, &str, &str, &str)> = [
        // An argument it does not read.
        "value = int(\"-1\", 10)\nassert f(value) == 0\nassert f(5) == 5",
        "assert f(*[-1]) == 0\nassert f(5) == 5",
        // Calls it does not follow.
        "assert [f(n) for n in (5, -1)] == [5, 0]\nassert f(5) == 5",
        "assert f(5) == 5\nassert f(f(-1)) == 0",
        "n = 5\nwhile n > -2:\n    assert f(n) == max(n, 0)\n    n -= 6\nassert f(5) == 5",
        "n = 5\nfor _ in range(2):\n    assert f(n) == max(n, 0)\n    n = -1\nassert f(5) == 5",
    ]
    .map(|body| (RETURN, clamp.0, clamp.1, body))
    .to_vec();
    assert_eq!(
        other_than(ExposureClass::Exposed, &rows)?,
        Vec::<String>::new()
    );
    Ok(())
}

#[test]
fn an_equal_value_that_a_test_tells_apart_keeps_the_credit() -> Result<(), String> {
    let copy = ("n", "n[:]");
    let half = ("n / 2", "n // 2");
    let apart = [
        // The same list, or a copy of it.
        (
            copy,
            "x = [1]\nf(x).append(2)\nassert x == [1, 2]\nassert f([1]) == [1]",
        ),
        (
            copy,
            "x = [1]\ny = f(x)\ny.append(2)\nassert x == [1, 2]\nassert f([1]) == [1]",
        ),
        // The same number, of another type.
        (half, "assert repr(f(4)) == \"2.0\"\nassert f(4) == 2"),
        (half, "assert isinstance(f(4), float)\nassert f(4) == 2"),
        // The same entries, in another order.
        (
            ("{\"a\": 1, \"b\": 2}", "{\"b\": 2, \"a\": 1}"),
            "assert list(f(1)) == [\"a\", \"b\"]\nassert f(1) == {\"a\": 1, \"b\": 2}",
        ),
    ]
    .map(|((old, new), body)| (RETURN, old, new, body));
    assert_eq!(
        other_than(ExposureClass::Exposed, &apart)?,
        Vec::<String>::new()
    );
    let alike = [(RETURN, half.0, half.1, "assert f(4) == 2")];
    assert_eq!(
        other_than(ExposureClass::WeaklyExposed, &alike)?,
        Vec::<String>::new()
    );
    Ok(())
}

#[test]
fn a_call_in_another_test_or_row_keeps_the_credit() -> Result<(), String> {
    let first = "from src.m import f\n\n\ndef test_f():\n    assert f(5) == 5\n";
    for (more, wanted) in [
        ("", ExposureClass::WeaklyExposed),
        (
            "\n\ndef test_weak():\n    assert not f(-1)\n",
            ExposureClass::Exposed,
        ),
        (
            "\n\n@pytest.mark.parametrize(\"a,b\", [(4, 4), (-1, 0)])\ndef test_rows(a, b):\n    assert f(a) == b\n",
            ExposureClass::Exposed,
        ),
        (
            "\n\n@pytest.mark.parametrize(\"a,b\", [(4, 4), (7, 7)])\ndef test_rows(a, b):\n    assert f(a) == b\n",
            ExposureClass::WeaklyExposed,
        ),
        (
            "\n\n@pytest.mark.parametrize(\"a,b\", [((4,), 4), ((-1,), 0)])\ndef test_rows(a, b):\n    assert f(*a) == b\n",
            ExposureClass::Exposed,
        ),
        (
            "\n\n@pytest.mark.parametrize(\"a,b\", [((4,), 4), ((7,), 7)])\ndef test_rows(a, b):\n    assert f(*a) == b\n",
            ExposureClass::WeaklyExposed,
        ),
        (
            "\n\n@pytest.mark.parametrize(\"a,b\", [([4], 4)])\ndef test_rows(a, b):\n    assert f(*a) == b\n",
            ExposureClass::WeaklyExposed,
        ),
        (
            "\n\n@pytest.mark.parametrize(\"a,b\", [({\"n\": 4}, 4)])\ndef test_rows(a, b):\n    assert f(**a) == b\n",
            ExposureClass::WeaklyExposed,
        ),
        (
            "\n\n@pytest.mark.parametrize(\"a,b\", [({\"n\": -1}, 0)])\ndef test_rows(a, b):\n    assert f(**a) == b\n",
            ExposureClass::Exposed,
        ),
        (
            "\n\ndef test_loop():\n    for value in (4, -1):\n        assert f(value) == max(value, 0)\n",
            ExposureClass::Exposed,
        ),
        (
            "\n\ndef test_loop():\n    for value in (4, 6):\n        assert f(value) == value\n",
            ExposureClass::WeaklyExposed,
        ),
        (
            "\n\ndef go(value):\n    return f(value)\n\n\ndef test_go():\n    assert go(-1) == 0\n",
            ExposureClass::Exposed,
        ),
    ] {
        let tests = format!("import pytest\n{first}{more}");
        let class = finding(RETURN, "max(n, 0)", "max(n, 1)", &tests)?.class;
        assert_eq!(class, wanted, "{more}");
    }
    Ok(())
}

#[test]
fn the_message_names_a_call_and_an_input_that_notices() -> Result<(), String> {
    let rows = [
        (
            "max(n, 0)",
            "max(n, 1)",
            "f(5) == 5",
            "n == 0",
            "`f(0)` returns `0` with the old line and `1` with the new one",
        ),
        (
            "n[:10]",
            "n[:9]",
            "f(\"abc\") == \"abc\"",
            "n == 'abcdefghij'",
            "`f('abcdefghij')` returns `'abcdefghij'` with",
        ),
        (
            "\",\".join(n)",
            "\";\".join(n)",
            "f([\"a\"]) == \"a\"",
            "n == ['a', 'a']",
            "`f(['a', 'a'])` returns `'a,a'` with",
        ),
    ];
    for (old, new, assertion, input, results) in rows {
        let finding = finding(RETURN, old, new, &test_of(&format!("assert {assertion}")))?;
        let missing = finding.missing.join("\n");
        assert!(
            missing.contains(results)
                && missing.contains(&format!("Add a test input where `{input}`.")),
            "{old} -> {new}: {missing}"
        );
        let named: Vec<&str> = finding
            .activation
            .missing_discriminators
            .iter()
            .map(|fact| fact.value.as_str())
            .collect();
        assert_eq!(named, [input]);
    }
    Ok(())
}

/// No input can notice these edits, so a test that pins the result exactly is
/// not weak (#17309).
#[test]
fn an_edit_that_changes_no_result_keeps_the_credit() -> Result<(), String> {
    let product = "def f(a, b):\n    return EDIT\n";
    let rows = [
        (product, "a * b", "b * a", "assert f(2, 3) == 6"),
        (product, "a + b", "b + a", "assert f(2, 3) == 5"),
        (RETURN, "n * 2", "2 * n", "assert f(3) == 6"),
        (RETURN, "not n > 3", "n <= 3", "assert f(3) is True"),
        (RETURN, "n", "n[:]", "assert f([1]) == [1]"),
        (RETURN, "sum(n)", "sum(n, 0)", "assert f([1, 2]) == 3"),
        (
            RETURN,
            "n.strip()",
            "n.lstrip().rstrip()",
            "assert f(\" a \") == \"a\"",
        ),
    ];
    assert_eq!(
        other_than(ExposureClass::Exposed, &rows)?,
        Vec::<String>::new()
    );
    // The same shape with an input that tells the versions apart.
    let apart = [
        (product, "a * b", "a + b", "assert f(2, 2) == 4"),
        (
            RETURN,
            "sum(n)",
            "sum(n, 1)",
            "assert f([]) == 0\nassert f([2]) == 2",
        ),
    ];
    assert_eq!(
        other_than(ExposureClass::WeaklyExposed, &apart[..1])?,
        Vec::<String>::new()
    );
    assert_eq!(
        other_than(ExposureClass::Exposed, &apart[1..])?,
        Vec::<String>::new()
    );
    Ok(())
}

/// Any code may change a module's dict after its definition, so it is read
/// only where the module does nothing but look into it.
#[test]
fn a_table_of_the_module_is_read_while_nothing_changes_it() -> Result<(), String> {
    let f = "\n\ndef f(n):\n    return D.get(EDIT)\n";
    let source = |more: &str| format!("D = {{\"a\": 1, \"b\": 2}}\n{more}{f}");
    let (old, new) = ("n", "n.lower()");
    for (more, other, wanted) in [
        ("", "", ExposureClass::WeaklyExposed),
        (
            "SIZE = len(D)\nhas = \"a\" in D\n",
            "from src.m import D\n\nTOP = D.get(\"a\")\n",
            ExposureClass::WeaklyExposed,
        ),
        ("D[\"a\"] = 2\n", "", ExposureClass::Exposed),
        ("D[\"a\"] += 2\n", "", ExposureClass::Exposed),
        ("D.update(a=2)\n", "", ExposureClass::Exposed),
        ("E = D\nE[\"a\"] = 2\n", "", ExposureClass::Exposed),
        ("fill(D)\n", "", ExposureClass::Exposed),
        (
            "",
            "from src.m import D\n\nD[\"a\"] = 2\n",
            ExposureClass::Exposed,
        ),
        (
            "",
            "import src.m\n\nsrc.m.D.update(a=2)\n",
            ExposureClass::Exposed,
        ),
    ] {
        let tests = test_of("assert f(\"a\") == 1");
        let class = finding_beside(other, &source(more), old, new, &tests)?.class;
        assert_eq!(class, wanted, "{more:?} {other:?}");
    }
    Ok(())
}

#[test]
fn a_name_another_module_writes_keeps_the_credit() -> Result<(), String> {
    let constant = "LIMIT = 2\n\n\ndef f(n):\n    return EDIT\n";
    let function = "def base(n):\n    return 2\n\n\ndef f(n):\n    return EDIT\n";
    let wrote = ExposureClass::Exposed;
    let read = ExposureClass::WeaklyExposed;
    for (source, name, other, wanted) in [
        (
            constant,
            "LIMIT",
            "import src.m\n\nsrc.m.LIMIT = 3\n",
            &wrote,
        ),
        (
            constant,
            "LIMIT",
            "import src.m\n\nTOP = src.m.LIMIT\n",
            &read,
        ),
        (
            function,
            "base(n)",
            "import src.m\n\nsrc.m.base = lambda n: 3\n",
            &wrote,
        ),
        (
            function,
            "base(n)",
            "import src.m\n\nsetattr(src.m, \"base\", int)\n",
            &wrote,
        ),
        (
            function,
            "base(n)",
            "import src.m\n\nTOP = src.m.base(1)\n",
            &read,
        ),
    ] {
        let (old, new) = (format!("n * {name}"), format!("n + {name}"));
        let tests = test_of("assert f(2) == 4");
        let class = finding_beside(other, source, &old, &new, &tests)?.class;
        assert_eq!(class, *wanted, "{other}");
    }
    Ok(())
}

/// No literal names the number where the answer changes, or the test has to
/// change two arguments.
#[test]
fn an_input_no_literal_names_is_found() -> Result<(), String> {
    // The parts of lists and dicts vary too, and their length.
    let rows = [
        (
            RETURN,
            "len(n) > 3",
            "len(n) >= 3",
            "assert f([1, 2, 3, 4, 5]) is True",
        ),
        (RETURN, "sum(n) * 2", "sum(n) * 3", "assert f([]) == 0"),
        (
            RETURN,
            "n[\"a\"] > 9",
            "n[\"a\"] >= 9",
            "assert f({\"a\": 1}) is False",
        ),
        (
            RETURN,
            "n.get(\"a\", 1)",
            "n.get(\"a\", 2)",
            "assert f({\"a\": 5}) == 5",
        ),
    ];
    assert_eq!(
        other_than(ExposureClass::WeaklyExposed, &rows)?,
        Vec::<String>::new()
    );
    for (source, new, assertion, input) in [
        (
            "def f(x):\n    return 2 * x EDIT\n",
            ">= 100",
            "assert f(0) is False",
            "`x == 50`",
        ),
        (
            "def f(x):\n    return x // 7 EDIT\n",
            ">= 100",
            "assert f(0) is False",
            "`x == 704`",
        ),
        (
            "def f(x, y):\n    return x - y EDIT\n",
            ">= 100",
            "assert f(0, 3) is False",
            "`x == 103`",
        ),
        (
            "def f(x, on):\n    return x EDIT and on\n",
            ">= 100",
            "assert f(0, False) is False",
            "`x == 100 and on == True`",
        ),
    ] {
        let finding = finding(source, "> 100", new, &test_of(assertion))?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{source}");
        let text = finding.missing.join("\n");
        assert!(text.contains(input), "{input}: {text}");
    }
    Ok(())
}

/// The input that notices the edit gives a parameter the test leaves out.
#[test]
fn a_parameter_the_tests_leave_out_is_varied_too() -> Result<(), String> {
    let source = "def f(n, extra=\"\"):\n    return n + extra.replace(\"a\", EDIT)\n";
    let finding = finding(
        source,
        "\"b\"",
        "\"c\"",
        &test_of("assert f(\"q\") == \"q\""),
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding.missing.join("\n").contains("`extra == 'a'`"),
        "{:?}",
        finding.missing
    );
    Ok(())
}

const COROUTINE: &str = "async def f(n):\n    return min(n, EDIT)\n";

/// A test that runs the coroutine of `f(argument)` and compares its result.
fn awaited(argument: i32, result: i32) -> [String; 2] {
    [
        format!(
            "import asyncio\nfrom src.m import f\n\n\ndef test_f():\n    assert asyncio.run(f({argument})) == {result}\n"
        ),
        format!(
            "import pytest\nfrom src.m import f\n\n\n@pytest.mark.asyncio\nasync def test_f():\n    assert await f({argument}) == {result}\n"
        ),
    ]
}

#[test]
fn a_coroutine_every_test_awaits_with_one_result_earns_no_credit() -> Result<(), String> {
    for (argument, result, class) in [
        (5, 5, ExposureClass::WeaklyExposed),
        (15, 10, ExposureClass::Exposed),
    ] {
        let [run, awaits] = awaited(argument, result);
        let read = finding(COROUTINE, "10", "20", &awaits)?;
        assert_eq!(read.class, class, "{awaits}");
        // Another rule holds back what `asyncio.run` returns, told apart or not.
        let read = finding(COROUTINE, "10", "20", &run)?;
        assert_eq!(read.class, ExposureClass::WeaklyExposed, "{run}");
    }
    Ok(())
}

/// `check` holds the assert, as most test files with a helper write it.
const CHECKED: &str = "from src.m import f\n\n\ndef check(value, want):\n    assert f(value) == want\n\n\ndef test_f():\n    check(5, 5)\n";

#[test]
fn a_call_through_an_assertion_helper_is_read_with_its_values() -> Result<(), String> {
    for (more, wanted) in [
        ("", ExposureClass::WeaklyExposed),
        ("    check(6, 6)\n", ExposureClass::WeaklyExposed),
        ("    check(0, 0)\n", ExposureClass::Exposed),
        // A call the rewrite leaves alone may pass any value.
        (
            "\n\ndef test_all():\n    for value in (0, 5):\n        check(value, value)\n",
            ExposureClass::Exposed,
        ),
    ] {
        let class = finding(
            RETURN,
            "max(n, 0)",
            "max(n, 1)",
            &format!("{CHECKED}{more}"),
        )?
        .class;
        assert_eq!(class, wanted, "{more}");
    }
    Ok(())
}

/// No tested call comes to the changed line. What stands there need not be
/// read, on one line or over several (#21521).
#[test]
fn a_line_no_call_runs_is_not_credited() -> Result<(), String> {
    let branch = |call: &str| {
        format!(
            "import x\n\n\ndef f(n):\n    kind = n > 5\n    if kind:\n        c = {call}\n        return c.go()\n    return n + 2\n"
        )
    };
    let one = branch("x.Calc(a=n, logs=[n] * EDIT)");
    let several = branch("x.Calc(\n            a=n,\n            logs=[n] * EDIT,\n        )");
    for source in [&one, &several] {
        let class = finding(source, "2", "3", &test_of("assert f(2) == 4"))?.class;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{source}");
    }
    let idle = finding(&several, "2", "3", &test_of("assert f(2) == 4"))?;
    let text = idle.missing.join("\n");
    assert!(
        text.contains("no related call runs the changed line"),
        "{text}"
    );
    // A call that comes to it is not read, so nothing is known.
    let both = test_of("assert f(2) == 4\nassert f(9) == 3");
    let class = finding(&several, "2", "3", &both)?.class;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}
