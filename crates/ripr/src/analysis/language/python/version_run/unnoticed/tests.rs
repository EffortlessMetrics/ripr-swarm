#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests that call the function at the telling input and check something else.

use crate::analysis::language::python::classify::{
    PythonNoBehaviorContext, classify_change_with_context,
};
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

const LIMIT: (&str, &str) = (
    "def fee(size):\n    if size > 5:\n        return \"many\"\n    return \"few\"\n",
    "def fee(size):\n    if size >= 5:\n        return \"many\"\n    return \"few\"\n",
);
const GUARD: (&str, &str) = (
    "def fee(size):\n    return \"few\"\n",
    "def fee(size):\n    if size >= 5:\n        return \"many\"\n    return \"few\"\n",
);
const FAR: &str = "    assert fee(1) == \"few\"\n    assert fee(9) == \"many\"\n";
const NEAR: &str = "    assert fee(1) == \"few\"\n";

/// The finding on the comparison of the new file.
fn finding(files: (&str, &str), tests: &str) -> Result<Finding, String> {
    finding_on("if ", files, tests)
}

/// The finding on the first line that holds `text`.
fn finding_on(text: &str, (old, new): (&str, &str), tests: &str) -> Result<Finding, String> {
    let (file, test_file) = (Path::new("src/m.py"), Path::new("tests/test_m.py"));
    let at = new
        .lines()
        .position(|line| line.contains(text))
        .ok_or("the new file must hold the comparison")?;
    let new_line = new.lines().nth(at).ok_or("the edited line")?;
    let replaced = old.lines().count() == new.lines().count();
    let old_line = old.lines().nth(at).filter(|_| replaced);
    classify_change_with_context(
        file,
        at + 1,
        new_line,
        old_line,
        &extract_owners(file, new),
        &extract_tests(test_file, tests),
        PythonNoBehaviorContext {
            sole_line_replacement: replaced,
            inserted_guard: !replaced,
            old_source: Some(old),
            ..Default::default()
        },
        Some(new),
    )
    .ok_or_else(|| "the edit must produce a finding".to_string())
}

/// A test that is right about other inputs, and one that holds `body`.
fn tests_of(above: &str, first: &str, body: &str) -> String {
    let body: String = body.lines().map(|line| format!("    {line}\n")).collect();
    format!(
        "from src.m import fee\n\n\n{above}def test_far():\n{first}\n\ndef test_five():\n{body}"
    )
}

/// The bodies whose class is not `wanted`, for the changed limit and for the
/// added guard.
fn other_than(wanted: ExposureClass, bodies: &[(&str, &str)]) -> Result<Vec<String>, String> {
    let mut wrong = Vec::new();
    for (above, body) in bodies {
        for (edit, first) in [(LIMIT, FAR), (GUARD, NEAR)] {
            let class = finding(edit, &tests_of(above, first, body))?.class;
            if class != wanted {
                wrong.push(format!("{body}: {class:?}"));
            }
        }
    }
    Ok(wrong)
}

const WRAP: &str = "def wrap(value):\n    return \"x\"\n\n\n";

#[test]
fn a_check_the_result_does_not_decide_earns_no_credit() -> Result<(), String> {
    let wrong = other_than(
        ExposureClass::WeaklyExposed,
        &[
            (WRAP, "assert wrap(fee(5)) == \"x\""),
            ("", "assert print(fee(5)) is None"),
            ("", "assert isinstance(fee(5), str) is True"),
            ("", "assert isinstance(fee(5), (int, str)) == True"),
            ("", "assert (type(fee(5)) == str) is True"),
            ("", "assert type(fee(5)) == str"),
            ("", "assert bool(fee(5)) is True"),
            ("", "assert (fee(5) in (\"few\", \"many\")) is True"),
            ("", "assert (fee(5) is not None) == True"),
            (
                "",
                "assert (fee(5) == \"few\" or fee(5) == \"many\") is True",
            ),
            ("", "assert fee(5)[10:] == \"\""),
            ("", "assert [fee(5)][1:] == []"),
            ("", "assert len([fee(5)]) == 1"),
            ("", "assert fee(5).count(\"z\") == 0"),
            ("", "assert fee(5).upper().isupper() is True"),
            ("", "got = (fee(5), 1)\nassert got[1] == 1"),
            (
                "",
                "got = {\"kind\": fee(5), \"n\": 1}\nassert got[\"n\"] == 1",
            ),
            (
                "",
                "assert sorted(set([\"few\", \"many\", fee(5)])) == [\"few\", \"many\"]",
            ),
            (
                "",
                "for size in [5, 6]:\n    assert isinstance(fee(size), str) is True",
            ),
            ("", "assert fee(1) == \"few\", fee(5)"),
            ("", "assert fee(5) == fee(5)"),
            // ripr reads a changed copy of a test with such an expected value.
            (
                "",
                "assert fee(abs(1)) == \"few\"\nassert isinstance(fee(5), str) is True",
            ),
            (
                "",
                "assert len(fee(abs(1))) == abs(3)\nassert isinstance(fee(5), str) is True",
            ),
        ],
    )?;
    assert_eq!(wrong, Vec::<String>::new());
    Ok(())
}

#[test]
fn a_check_the_result_decides_keeps_the_credit() -> Result<(), String> {
    let wrong = other_than(
        ExposureClass::Exposed,
        &[
            ("", "assert fee(5) == \"many\""),
            ("", "assert (fee(5) == \"many\") is True"),
            ("", "assert len(fee(5)) == 4"),
            ("", "assert [fee(5)] == [\"many\"]"),
            (
                "",
                "got = {\"kind\": fee(5), \"n\": 1}\nassert got[\"kind\"] == \"many\"",
            ),
            (
                "",
                "assert isinstance(fee(5), str) is True\nassert fee(5) == \"many\"",
            ),
            ("", "assert fee(5) == \"many\", fee(1)"),
            // The helper returns what it is given.
            (
                "def wrap(value):\n    return value + \"!\"\n\n\n",
                "assert wrap(fee(5)) == \"many!\"",
            ),
        ],
    )?;
    assert_eq!(wrong, Vec::<String>::new());
    Ok(())
}

/// Each of these may notice the edit in a way the run does not show.
#[test]
fn a_test_that_cannot_be_run_whole_keeps_the_credit() -> Result<(), String> {
    let weak = "assert isinstance(fee(5), str) is True";
    let mut wrong = Vec::new();
    for (above, body) in [
        // A name of the file stands for the built-in.
        (
            "def isinstance(value, kind):\n    return value == \"many\"\n\n\n",
            weak.to_string(),
        ),
        ("", format!("isinstance = check\n{weak}")),
        // A statement or a call that is not modelled.
        (
            "",
            format!("{weak}\nwith open(\"x\") as out:\n    out.write(fee(5))"),
        ),
        ("", format!("{weak}\nrecord(fee(5))")),
        (
            "",
            format!("{weak}\nassert not [fee(n) for n in range(5, 6) if fee(n) != \"many\"]"),
        ),
        // A check that fails says that something was misread.
        ("", format!("{weak}\nassert fee(5) == \"none\"")),
        // Another way to the function.
        (
            "def test_table():\n    table = {5: fee}\n    assert table[5](5) == \"many\"\n\n\n",
            weak.to_string(),
        ),
        (
            "class Base:\n    def check(self):\n        assert fee(5) == \"many\"\n\n\nclass TestFee(Base):\n    def test_all(self):\n        self.check()\n\n\n",
            weak.to_string(),
        ),
    ] {
        let class = finding(LIMIT, &tests_of(above, FAR, &body))?.class;
        if class != ExposureClass::Exposed {
            wrong.push(format!("{above}{body}: {class:?}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    Ok(())
}

const CHECKED: (&str, &str) = (
    "def fee(size):\n    if size < 0:\n        raise ValueError(\"negative size\")\n    return \"few\"\n",
    "def fee(size):\n    if size <= 0:\n        raise ValueError(\"negative size\")\n    return \"few\"\n",
);

/// `edit` is of the check that raises, or of a line below it.
#[test]
fn an_expected_error_is_a_check() -> Result<(), String> {
    let below = CHECKED.0.replace(
        "    return",
        "    if size > 5:\n        return \"many\"\n    return",
    );
    let limit = below.replace("> 5", ">= 5");
    let raises = "import pytest\nfrom src.m import fee\n\n\ndef test_raises():\n    with pytest.raises(ERROR):\n        fee(-1)\n\n\ndef test_other():\n    assert fee(9) == \"many\"\n    assert isinstance(fee(5), str) is True\n";
    let mut wrong = Vec::new();
    for (error, wanted) in [
        ("ValueError", ExposureClass::WeaklyExposed),
        (
            "ValueError, match=\"negative\"",
            ExposureClass::WeaklyExposed,
        ),
        // Not surely what is raised.
        ("Exception", ExposureClass::Exposed),
        ("ValueError, match=\"^neg\"", ExposureClass::Exposed),
        ("ValueError, match=\"positive\"", ExposureClass::Exposed),
        ("TypeError", ExposureClass::Exposed),
    ] {
        let found = finding_on(
            "size >= 5",
            (&below, &limit),
            &raises.replace("ERROR", error),
        )?;
        if found.class != wanted {
            wrong.push(format!("{error}: {:?}", found.class));
        }
    }
    let noticed = "import pytest\nfrom src.m import fee\n\n\ndef test_raises():\n    with pytest.raises(ValueError, match=\"negative\"):\n        fee(0)\n\n\ndef test_other():\n    assert fee(1) == \"few\"\n";
    let found = finding_on("size <= 0", CHECKED, noticed)?;
    if found.class != ExposureClass::Exposed {
        wrong.push(format!("the edited check: {:?}", found.class));
    }
    // Only an input that raises tells these two apart.
    let old = "def fee(size):\n    return size\n";
    let new =
        "def fee(size):\n    if size == 4:\n        raise ValueError(\"four\")\n    return size\n";
    let found = finding_on(
        "if size == 4",
        (old, new),
        "from src.m import fee\n\n\ndef test_fee():\n    assert fee(6) == 6\n",
    )?;
    let text = format!("{:?}", found.missing);
    if !text
        .contains("`fee(4)` returns `4` with the old line and raises `ValueError` with the new one")
    {
        wrong.push(text);
    }
    assert_eq!(wrong, Vec::<String>::new());
    Ok(())
}

#[test]
fn unittest_checks_are_run() -> Result<(), String> {
    let case = |own: &str, check: &str| {
        format!(
            "import unittest\nfrom src.m import fee\n\n\nclass TestFee(unittest.TestCase):\n{own}    def test_far(self):\n        self.assertEqual(fee(1), \"few\")\n        self.assertEqual(fee(9), \"many\")\n\n    def test_five(self):\n        {check}\n"
        )
    };
    let mut wrong = Vec::new();
    for (own, check, wanted) in [
        (
            "",
            "self.assertEqual(fee(5)[10:], \"\")",
            ExposureClass::WeaklyExposed,
        ),
        (
            "",
            "self.assertEqual(fee(1), \"few\", fee(5))",
            ExposureClass::WeaklyExposed,
        ),
        (
            "",
            "self.assertEqual(fee(1), \"few\", msg=fee(5))",
            ExposureClass::WeaklyExposed,
        ),
        (
            "",
            "self.assertEqual(fee(5), \"many\")",
            ExposureClass::Exposed,
        ),
        // The class compares in its own way.
        (
            "    def assertEqual(self, left, right):\n        assert left in (right, \"many\")\n\n",
            "self.assertEqual(fee(5)[10:], \"\")",
            ExposureClass::StaticUnknown,
        ),
    ] {
        let class = finding(LIMIT, &case(own, check))?.class;
        if class != wanted {
            wrong.push(format!("{own}{check}: {class:?}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    Ok(())
}

/// What a table leaves out, a name the file binds, and a caught error.
#[test]
fn what_the_run_would_misread_keeps_the_credit() -> Result<(), String> {
    let weak = "assert isinstance(fee(5), str) is True";
    let mut wrong = Vec::new();
    for (above, body) in [
        (
            "bool = lambda value: value == \"many\"\n\n\n",
            format!("{weak}\nassert bool(fee(5))"),
        ),
        (
            "def len(value):\n    return 0 if value == \"few\" else 4\n\n\n",
            format!("{weak}\nassert len(fee(5))"),
        ),
        ("", format!("{weak}\nprint(\"fee\", end=fee(5))")),
        (
            "bool = {\"many\": 1}.get\n\n\ndef told(value):\n    return bool(value)\n\n\n",
            format!("{weak}\nassert told(fee(5))"),
        ),
        (
            "import pytest\n\n\n@pytest.mark.parametrize(\"size\", [9, pytest.param(5, marks=pytest.mark.xfail(strict=True))])\ndef test_table(size):\n    assert fee(size) == \"few\" or size == 9\n\n\n",
            weak.to_string(),
        ),
    ] {
        let class = finding(LIMIT, &tests_of(above, FAR, &body))?.class;
        if class != ExposureClass::Exposed {
            wrong.push(format!("{above}{body}: {class:?}"));
        }
    }
    let old = "def fee(size):\n    if size < 0:\n        raise ValueError(\"negative\")\n    if size > 5:\n        return \"many\"\n    return \"few\"\n";
    let new = old.replace("> 5", ">= 5");
    let tests = "import pytest\nfrom src.m import fee\n\n\ndef test_far():\n    assert fee(1) == \"few\"\n    assert fee(9) == \"many\"\n\n\ndef test_blind():\n    assert isinstance(fee(5), str) is True\n\n\ndef test_five():\n    error = None\n    with pytest.raises(ValueError) as error:\n        fee(-1)\n    assert error is None or fee(5) == \"many\"\n";
    let found = finding_on("size >= 5", (old, &new), tests)?;
    if found.class != ExposureClass::Exposed {
        wrong.push(format!("as error: {:?}", found.class));
    }
    assert_eq!(wrong, Vec::<String>::new());
    Ok(())
}

/// With a second edit in the file, what this one does alone is not known.
#[test]
fn two_edits_are_not_read_as_one() -> Result<(), String> {
    let old = "def fee(size):\n    if size > 5:\n        return \"many\"\n    return \"few\"\n";
    let new =
        "def fee(size):\n    if size >= 5:\n        return \"many\"\n    return \"\" + \"few\"\n";
    let found = finding(
        (old, new),
        &tests_of("", FAR, "assert isinstance(fee(5), str) is True"),
    )?;
    assert_eq!(found.class, ExposureClass::Exposed);
    // Together the edits answer 1 as before; each one alone does not.
    let old = "def fee(size):\n    base = size + 1\n\n\n    return base - size\n";
    let new = "def fee(size):\n    base = size + 2\n\n\n    return base - 2 * size\n";
    let found = finding_on(
        "base = size + 2",
        (old, new),
        "from src.m import fee\n\n\ndef test_one():\n    assert fee(1) == 1\n",
    )?;
    assert!(
        !format!("{:?}", found.missing).contains("every related test passes"),
        "{:?}",
        found.missing
    );
    Ok(())
}

/// `size > 5` made `5 < size` changes no answer.
#[test]
fn an_edit_no_input_tells_apart_keeps_the_credit() -> Result<(), String> {
    let old = "def fee(size):\n    size = int(size)\n    if size > 5:\n        return \"many\"\n    return \"few\"\n";
    let new = "def fee(size):\n    size = int(size)\n    if 5 < size:\n        return \"many\"\n    return \"few\"\n";
    let found = finding(
        (old, new),
        &tests_of(
            "",
            FAR,
            "assert fee(5) == \"few\"\nassert fee(6) == \"many\"",
        ),
    )?;
    assert_eq!(found.class, ExposureClass::Exposed);
    // `2.5` tells these apart, but no whole number does (RIPR-SPEC-0028).
    let old = "def fee(size):\n    if size >= 3:\n        return True\n    return False\n";
    let new = old.replace(">= 3", "> 2");
    let tests = "from src.m import fee\n\n\ndef test_low():\n    assert fee(2) == False\n\n\ndef test_high():\n    size = int(\"3\")\n    assert fee(3) == True\n    assert fee(size) == True\n";
    let found = finding_on("size > 2", (old, &new), tests)?;
    assert_eq!(found.class, ExposureClass::Exposed);
    Ok(())
}

/// One line wrapped onto several holds an unclosed bracket.
#[test]
fn a_wrapped_line_is_read_to_its_end() -> Result<(), String> {
    let old = "def fee(size):\n    return max(size, 0)\n";
    let tests = "from src.m import fee\n\n\ndef test_five():\n    assert fee(5) == 5\n";
    for (new, line, class) in [
        (
            "max(\n        size, 0\n    )",
            "return max(",
            ExposureClass::Exposed,
        ),
        (
            "max(\n        size, 1\n    )",
            "return max(",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let new = old.replace("max(size, 0)", new);
        let found = finding_on(line, (old, &new), tests)?;
        assert_eq!(found.class, class, "{new}");
    }
    Ok(())
}

/// A `yield` on a path the call never takes still changes what it returns.
#[test]
fn a_function_made_a_generator_is_not_run() -> Result<(), String> {
    let old = "def fee(size):\n    total = size * 2\n    return total\n";
    let new = "def fee(size):\n    if size > 100:\n        yield 0\n    total = max(size, 1) * 2\n    return total\n";
    let tests = "from src.m import fee\n\n\ndef test_five():\n    assert fee(5) == 10\n";
    // The default of a lambda runs in the function that holds it.
    for new in [
        new.to_string(),
        new.replace("yield 0", "key = lambda a=(yield): a"),
    ] {
        let found = finding_on("total = max", (old, &new), tests)?;
        assert_eq!(found.class, ExposureClass::Exposed, "{new}");
    }
    Ok(())
}

/// The entry an edit adds to a long table is an input to try.
#[test]
fn a_long_line_is_searched_to_its_end() -> Result<(), String> {
    for value in ["7", "(7, 1, 2, 3, 4, 5, 6, 8)"] {
        let table = (0..95)
            .map(|at| format!("\"k{at}\": {}", value.replace('7', &(at + 100).to_string())))
            .collect::<Vec<_>>()
            .join(", ");
        let old = format!("def fee(code):\n    return {{{table}}}.get(code, 0)\n");
        let new = old.replace("}", &format!(", \"last\": {value}}}"));
        let tests = "from src.m import fee\n\n\ndef test_other():\n    assert fee(\"US\") == 0\n";
        let found = finding_on("return {", (&old, &new), tests)?;
        assert_eq!(found.class, ExposureClass::WeaklyExposed, "{value}");
    }
    Ok(())
}

#[test]
fn the_message_asks_for_the_missing_check() -> Result<(), String> {
    let found = finding(
        LIMIT,
        &tests_of("", FAR, "assert isinstance(fee(5), str) is True"),
    )?;
    let missing = found
        .activation
        .missing_discriminators
        .iter()
        .map(|missing| missing.value.as_str())
        .collect::<Vec<_>>();
    assert_eq!(missing, ["fee(5) == 'many'"]);
    // Only the first test lacks the input, and the check is no input to add.
    let misses = found
        .related_tests
        .iter()
        .filter(|row| row.miss == Some(crate::domain::RelatedTestMiss::MissingInput))
        .map(|row| (row.name.as_str(), row.miss_support.is_none()))
        .collect::<Vec<_>>();
    assert_eq!(misses, [("test_far", true)]);
    let text = format!("{:?}", found.missing);
    assert!(
        text.contains("every related test passes with the old code and with the new code")
            && text.contains("Assert `fee(5) == 'many'`"),
        "{text}"
    );
    Ok(())
}
