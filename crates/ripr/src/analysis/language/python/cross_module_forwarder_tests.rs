#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A test that reaches a changed limit through a pure forwarder in another
//! project file or in the same one (#21491): its input counts only when the
//! forwarder certainly runs the changed function with that input.

use super::call_chain_tests::classify;
use crate::domain::ExposureClass;

type Check = Result<(), String>;

const CORE: &str =
    "def fee(size):\n    if size >= 5:\n        return \"many\"\n    return \"few\"\n";
const FAR: &str = "from core import fee\n\n\ndef test_far():\n    assert fee(1) == \"few\"\n    assert fee(9) == \"many\"\n";
const APP: &str = "from core import fee\n\n\ndef run(size):\n    return fee(size)\n";
const AT: &str = "from app import run\n\n\ndef test_at():\n    assert run(5) == \"few\"\n";

fn class(app: &str, test: &str, extra: &[(&str, &str)]) -> Result<ExposureClass, String> {
    let mut files = vec![
        ("core.py", CORE),
        ("app.py", app),
        ("test_core.py", FAR),
        ("test_app.py", test),
    ];
    files.extend_from_slice(extra);
    classify(
        &files,
        "core.py",
        2,
        "    if size > 5:",
        "    if size >= 5:",
    )
    .map(|finding| finding.class)
}

#[test]
fn a_forwarder_in_another_file_supplies_the_boundary_input() -> Check {
    for app in [
        APP.to_string(),
        APP.replace("    return", "    \"\"\"Run.\"\"\"\n    return"),
        APP.replace("(size):", "(\n    size: int,\n) -> str:"),
        APP.replace("import fee", "import fee as calc")
            .replace("return fee", "return calc"),
    ] {
        assert_eq!(class(&app, AT, &[])?, ExposureClass::Exposed, "{app}");
        // The same project with no call at the limit is still a gap.
        let off = AT.replace("run(5)", "run(4)");
        assert_eq!(
            class(&app, &off, &[])?,
            ExposureClass::WeaklyExposed,
            "{app}"
        );
    }
    Ok(())
}

#[test]
fn a_function_that_may_not_run_the_owner_as_called_supplies_no_input() -> Check {
    let body = |body: &str| format!("from core import fee\n\n\n{body}");
    for app in [
        body("def run(size):\n    return fee(size + 0)\n"),
        body("def run(size):\n    if size == 5:\n        return \"few\"\n    return fee(size)\n"),
        body("def run(size, fee=str):\n    return fee(size)\n"),
        body("def run(size):\n    out = fee(size)\n    out = \"few\"\n    return out\n"),
        body("def run(size):\n    out = fee(size)\n    return size\n"),
        body(
            "def fixed(call):\n    return str\n\n\n@fixed\ndef run(size):\n    return fee(size)\n",
        ),
        // The name does not certainly hold the import.
        format!("{APP}\n\nfee = str\n"),
        format!("{APP}\n\nrun = str\n"),
        APP.replace("import fee\n", "import fee\nfrom fast import *\n"),
        APP.replace("import fee\n", "import fee\nfrom fast import fee\n"),
        APP.replace("from core", "from fast"),
    ] {
        let fast = [("fast.py", "def fee(size):\n    return \"few\"\n")];
        assert_ne!(class(&app, AT, &fast)?, ExposureClass::Exposed, "{app}");
    }
    Ok(())
}

#[test]
fn a_test_that_may_run_a_stand_in_supplies_no_input() -> Check {
    let stand_in = "lambda size: \"few\"";
    let at = "    assert run(5) == \"few\"\n";
    for test in [
        format!(
            "from app import run\n\n\ndef test_at(monkeypatch):\n    monkeypatch.setattr(\"app.fee\", {stand_in})\n{at}"
        ),
        format!(
            "from unittest.mock import patch\nfrom app import run\n\n\n@patch(\"app.fee\", return_value=\"few\")\ndef test_at(_fee):\n{at}"
        ),
        format!(
            "import app\nfrom app import run\n\n\ndef test_at():\n    app.fee = {stand_in}\n{at}"
        ),
        format!(
            "import pytest\nfrom app import run\n\n\n@pytest.fixture(autouse=True)\ndef swap(monkeypatch):\n    monkeypatch.setattr(\"app.fee\", {stand_in})\n\n\ndef test_at():\n{at}"
        ),
        format!("from other import run\n\n\ndef test_at():\n{at}"),
        format!("from app import run\n\n\ndef test_at():\n    run = {stand_in}\n{at}"),
        format!("import app\n\n\ndef run(size):\n    return \"few\"\n\n\ndef test_at():\n{at}"),
        format!("import pytest\nfrom app import run\n\n\n@pytest.mark.skip\ndef test_at():\n{at}"),
        "from app import run\n\n\ndef test_at():\n    assert run(5) is not None\n".to_string(),
        "from app import run\n\n\ndef test_at():\n    run(5)\n    assert len(\"abc\") == 3\n"
            .to_string(),
    ] {
        let other = [("other.py", "def run(size):\n    return \"few\"\n")];
        assert_ne!(class(APP, &test, &other)?, ExposureClass::Exposed, "{test}");
    }
    Ok(())
}

#[test]
fn a_forwarder_in_another_file_enters_a_changed_arm() -> Check {
    let core = CORE.replace("many", "lots");
    let far = "from core import fee\n\n\ndef test_far():\n    assert fee(1) == \"few\"\n";
    for (call, expected) in [
        ("assert run(9) == \"lots\"", ExposureClass::Exposed),
        ("assert run(2) == \"few\"", ExposureClass::WeaklyExposed),
    ] {
        let test = format!("from app import run\n\n\ndef test_arm():\n    {call}\n");
        let finding = classify(
            &[
                ("core.py", &core),
                ("app.py", APP),
                ("test_core.py", far),
                ("test_app.py", &test),
            ],
            "core.py",
            3,
            "        return \"many\"",
            "        return \"lots\"",
        )?;
        assert_eq!(finding.class, expected, "{call}: {finding:?}");
    }
    Ok(())
}

/// The class with `run` in a file of its own and with `run` beside `fee`.
fn both_places(run: &str, test: &str) -> Result<[ExposureClass; 2], String> {
    let apart = class(&format!("from core import fee\n\n\n{run}"), test, &[])?;
    let core = format!("{CORE}\n\n{run}");
    let test = test.replace("app", "core");
    let beside = classify(
        &[
            ("core.py", &core),
            ("test_core.py", FAR),
            ("test_app.py", &test),
        ],
        "core.py",
        2,
        "    if size > 5:",
        "    if size >= 5:",
    )?;
    Ok([apart, beside.class])
}

const RUN: &str = "def run(size):\n    return fee(size)\n";

#[test]
fn a_forwarder_may_name_and_pass_its_parameters_its_own_way() -> Check {
    for run in [
        RUN,
        "def run(amount):\n    return fee(amount)\n",
        "def run(size):\n    return fee(size=size)\n",
        "def run(amount):\n    out = fee(amount)\n    return out\n",
    ] {
        assert_eq!(
            both_places(run, AT)?,
            [ExposureClass::Exposed, ExposureClass::Exposed],
            "{run}"
        );
        assert_eq!(
            both_places(run, &AT.replace("run(5)", "run(4)"))?,
            [ExposureClass::WeaklyExposed, ExposureClass::WeaklyExposed],
            "{run}"
        );
    }
    Ok(())
}

/// `run(size, on)` for `fee(on, size)` would swap the two, so a parameter
/// that has another owner parameter's name is not read.
#[test]
fn a_forwarder_that_swaps_the_parameters_supplies_no_input() -> Check {
    let core = CORE.replace("(size)", "(on, size)");
    let far = FAR.replace("(1)", "(0, 1)").replace("(9)", "(0, 9)");
    for (run, call, expected) in [
        ("run(size, on)", "run(5, 1)", ExposureClass::WeaklyExposed),
        (
            "run(first, then)",
            "run(5, 1)",
            ExposureClass::WeaklyExposed,
        ),
        ("run(first, then)", "run(1, 5)", ExposureClass::Exposed),
        (
            "run(first, then)",
            "run(then=5, first=1)",
            ExposureClass::Exposed,
        ),
    ] {
        let app = format!(
            "from core import fee\n\n\ndef {run}:\n    return fee{}\n",
            run.trim_start_matches("run")
        );
        let finding = classify(
            &[
                ("core.py", &core),
                ("app.py", &app),
                ("test_core.py", &far),
                ("test_app.py", &AT.replace("run(5)", call)),
            ],
            "core.py",
            2,
            "    if size > 5:",
            "    if size >= 5:",
        )?;
        assert_eq!(finding.class, expected, "{run} {call}: {finding:?}");
    }
    Ok(())
}

/// `fee(n=n)` puts `n` into `**extras` and leaves `size` at its default, so the
/// call never reaches the limit. By position the same names give `size`.
#[test]
fn a_keyword_that_is_no_parameter_of_the_owner_supplies_no_input() -> Check {
    let core = CORE.replace("(size)", "(size=1, **extras)");
    for (call, expected) in [
        ("fee(n=n)", ExposureClass::WeaklyExposed),
        ("fee(n)", ExposureClass::Exposed),
    ] {
        let app = format!("from core import fee\n\n\ndef run(n):\n    return {call}\n");
        let finding = classify(
            &[
                ("core.py", &core),
                ("app.py", &app),
                ("test_core.py", FAR),
                ("test_app.py", AT),
            ],
            "core.py",
            2,
            "    if size > 5:",
            "    if size >= 5:",
        )?;
        assert_eq!(finding.class, expected, "{call}: {finding:?}");
    }
    Ok(())
}

#[test]
fn a_stored_result_counts_when_an_exact_check_reads_it() -> Check {
    let import = "from app import run\n\n\n";
    for test in [
        format!("{import}def test_at():\n    got = run(5)\n    assert got == \"few\"\n"),
        format!("{import}def test_at():\n    got = run(5)\n    assert \"few\" == got\n"),
        "import app\n\n\ndef test_at():\n    assert app.run(5) == \"few\"\n".to_string(),
        "import app\n\n\ndef test_at():\n    got = app.run(5)\n    assert got == \"few\"\n"
            .to_string(),
        format!(
            "import pytest\n{import}@pytest.mark.parametrize(\"size, want\", [(1, \"few\"), (5, \"few\")])\ndef test_at(size, want):\n    got = run(size)\n    assert got == want\n"
        ),
        format!(
            "import unittest\n{import}class TestRun(unittest.TestCase):\n    def test_at(self):\n        got = run(5)\n        self.assertEqual(got, \"few\")\n"
        ),
        format!(
            "{import}def test_at(monkeypatch):\n    monkeypatch.setenv(\"LEVEL\", \"1\")\n    got = run(5)\n    assert got == \"few\"\n"
        ),
    ] {
        assert_eq!(
            both_places(RUN, &test)?,
            [ExposureClass::Exposed, ExposureClass::Exposed],
            "{test}"
        );
    }
    Ok(())
}

#[test]
fn a_stored_result_nothing_pins_supplies_no_input() -> Check {
    for body in [
        // The call at the limit is not the one the check reads.
        "    got = run(5)\n    low = run(1)\n    assert low == \"few\"\n",
        "    run(5)\n    low = run(1)\n    assert low == \"few\"\n",
        "    got = run(5)\n    other = run(5)\n    assert got == other\n",
        "    got = run(5)\n    got = \"few\"\n    assert got == \"few\"\n",
        "    got = run(5)\n    assert got == \"few\" or True\n",
        "    got = run(5)\n    assert got in (\"few\", \"many\")\n",
        "    got = run(5)\n    assert len(got) > 2\n",
        "    got = run(5)\n    from words import got\n    assert got == \"few\"\n",
        "    got = run(5)\n    if got == \"none\":\n        assert got == \"few\"\n",
        "    got = run(5)\n    try:\n        assert got == \"few\"\n    except AssertionError:\n        pass\n",
    ] {
        let test = format!("from app import run\n\n\ndef test_at():\n{body}");
        assert_eq!(
            both_places(RUN, &test)?,
            [ExposureClass::WeaklyExposed, ExposureClass::WeaklyExposed],
            "{test}"
        );
    }
    Ok(())
}

#[test]
fn a_patched_function_supplies_no_input() -> Check {
    let import = "from unittest.mock import patch\nfrom app import run\n\n\n";
    let held = "got = run(5)\n        assert got == \"few\"\n";
    for test in [
        format!(
            "{import}def test_at():\n    with patch(\"app.fee\", return_value=\"few\"):\n        {held}"
        ),
        format!(
            "{import}@patch(\"app.fee\", new=lambda size: \"few\")\ndef test_at():\n    {}",
            held.replace("        assert", "    assert")
        ),
    ] {
        for class in both_places(RUN, &test)? {
            assert_ne!(class, ExposureClass::Exposed, "{test}");
        }
    }
    // A plain forwarder beside the owner is still read under a patch of
    // something else.
    let other = format!(
        "{import}def test_at():\n    with patch(\"os.getcwd\"):\n        assert run(5) == \"few\"\n"
    );
    assert_eq!(both_places(RUN, &other)?[1], ExposureClass::Exposed);
    Ok(())
}

/// The class of the changed arm `return "many"` in a forwarder's test.
fn arm(test_body: &str) -> Result<ExposureClass, String> {
    let core = CORE.replace("many", "lots");
    let test = format!("from app import run\n\n\ndef test_arm():\n{test_body}");
    classify(
        &[
            ("core.py", &core),
            ("app.py", APP),
            (
                "test_core.py",
                "from core import fee\n\n\ndef test_far():\n    assert fee(1) == \"few\"\n",
            ),
            ("test_app.py", &test),
        ],
        "core.py",
        3,
        "        return \"many\"",
        "        return \"lots\"",
    )
    .map(|finding| finding.class)
}

/// One exact check of the forwarder says nothing about its other calls.
#[test]
fn a_call_nothing_pins_enters_no_changed_arm() -> Check {
    let low = "    assert run(1) == \"few\"\n";
    assert_eq!(
        arm(&format!("    assert run(9) == \"lots\"\n{low}"))?,
        ExposureClass::Exposed
    );
    for call in [
        "    run(9)\n",
        "    print(run(9))\n",
        "    for size in (7, 8, 9):\n        run(size)\n",
        "    assert run(9) is not None\n",
        "    assert run(9) in (\"many\", \"lots\")\n",
        "    assert len(run(9)) == 4\n",
        "    \"\"\"\n    assert run(9) == \"lots\"\n    \"\"\"\n",
        "    for size in (9, 1):\n        got = run(size)\n    assert got == \"few\"\n",
    ] {
        assert_eq!(
            arm(&format!("{call}{low}"))?,
            ExposureClass::WeaklyExposed,
            "{call}"
        );
    }
    Ok(())
}

/// `run(0, True)` enters the changed arm and gets `0` from `size * 2` and
/// from `size * 3`.
#[test]
fn forwarded_calls_that_tell_no_difference_leave_the_gap() -> Check {
    let core = "def fee(size, on=False):\n    if on:\n        return size * 3\n    return size\n";
    for run in [
        "def run(size, on):\n    return fee(size, on)\n",
        "def run(count, flag):\n    return fee(count, flag)\n",
    ] {
        for (call, expected) in [
            ("run(0, True) == 0", ExposureClass::WeaklyExposed),
            ("run(1, True) == 3", ExposureClass::Exposed),
        ] {
            let app = format!("from core import fee\n\n\n{run}");
            let test = format!("from app import run\n\n\ndef test_run():\n    assert {call}\n");
            let finding = classify(
                &[
                    ("core.py", core),
                    ("app.py", &app),
                    (
                        "test_core.py",
                        "from core import fee\n\n\ndef test_far():\n    assert fee(3) == 3\n",
                    ),
                    ("test_app.py", &test),
                ],
                "core.py",
                3,
                "        return size * 2",
                "        return size * 3",
            )?;
            assert_eq!(finding.class, expected, "{run} {call}: {finding:?}");
        }
    }
    Ok(())
}

/// The name the test imports is no longer the forwarder.
#[test]
fn a_forwarder_its_own_file_rebinds_supplies_no_input() -> Check {
    for run in [
        "def run(amount):\n    return fee(amount)\n\n\nrun = lambda amount: \"few\"\n",
        "def run(amount):\n    return fee(amount)\n\n\nfor run in [str]:\n    pass\n",
    ] {
        for class in both_places(run, AT)? {
            assert_ne!(class, ExposureClass::Exposed, "{run}");
        }
    }
    Ok(())
}

/// A second import of the module beside the plain one.
#[test]
fn a_plain_forwarder_keeps_its_credit_beside_a_module_import() -> Check {
    let test = AT.replace("from app import run", "import app\nfrom app import run");
    assert_eq!(
        both_places(RUN, &test)?,
        [ExposureClass::Exposed, ExposureClass::Exposed]
    );
    let star = AT.replace("from app import run", "import app\nfrom app import *");
    assert_eq!(both_places(RUN, &star)?[1], ExposureClass::Exposed);
    Ok(())
}

/// The test's file stores a stand-in in a form no patch reader names.
#[test]
fn a_store_anywhere_in_the_test_file_supplies_no_input() -> Check {
    let at = "    assert app.run(5) == \"few\"\n";
    for (before, inside) in [
        (
            "def swap():\n    app.fee = lambda size: \"few\"\n\n\n",
            "    swap()\n",
        ),
        ("", "    app.fee, kept = (lambda size: \"few\"), app.fee\n"),
        ("", "    app.fee: object = lambda size: \"few\"\n"),
        ("", "    app.other = app.fee = lambda size: \"few\"\n"),
        (
            "",
            "    module = app\n    module.fee = lambda size: \"few\"\n",
        ),
        ("for app.fee in [lambda size: \"few\"]:\n    pass\n\n\n", ""),
        (
            "def test_before():\n    app.fee = lambda size: \"few\"\n\n\n",
            "",
        ),
    ] {
        let test = format!("import app\n\n\n{before}def test_at():\n{inside}{at}");
        for class in both_places(RUN, &test)? {
            assert_ne!(class, ExposureClass::Exposed, "{test}");
        }
    }
    Ok(())
}

/// The forwarded call gets one answer from both lines, but the direct test,
/// whose inputs are not read, holds the limit and catches the edit.
#[test]
fn an_unread_direct_test_keeps_the_credit() -> Check {
    let core = "def fee(size, on):\n    if size >= 5:\n        return \"many\" if on else \"few\"\n    return \"few\"\n\n\ndef run(size, on):\n    return fee(size, on)\n";
    let finding = classify(
        &[
            ("core.py", core),
            (
                "test_core.py",
                "import pytest\nfrom core import fee\n\n\n@pytest.mark.parametrize(\"size\", list(range(1, 6)))\ndef test_far(size):\n    assert fee(size, True) == \"few\"\n",
            ),
            (
                "test_app.py",
                "from core import run\n\n\ndef test_run():\n    assert run(5, False) == \"few\"\n",
            ),
        ],
        "core.py",
        2,
        "    if size > 5:",
        "    if size >= 5:",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// The compared name holds a literal only until the body binds it again. A
/// plain forwarder beside the owner is read by the older rule, which does not
/// look at the expected value.
#[test]
fn an_expected_name_bound_again_supplies_no_input() -> Check {
    for again in ["want = run(4)", "want = str(\"few\")", "want[0] = run(4)"] {
        let test = format!(
            "from app import run\n\n\ndef test_at():\n    for want in [\"few\"]:\n        {again}\n        assert run(5) == want\n"
        );
        assert_eq!(
            both_places(RUN, &test)?[0],
            ExposureClass::WeaklyExposed,
            "{test}"
        );
    }
    Ok(())
}

/// A fixture of a `conftest.py` that swaps the function in any form of store
/// leaves the test's call to a stand-in. One that stores nothing does not.
#[test]
fn a_fixture_that_stores_in_another_form_supplies_no_input() -> Check {
    let conftest = |body: &str| {
        format!(
            "import pytest\nimport app\n\n\ndef stand_in(size):\n    return \"few\"\n\n\n@pytest.fixture\ndef go():\n{body}    yield\n"
        )
    };
    let read = |body: &str, test: &str| class(APP, test, &[("conftest.py", &conftest(body))]);
    for call in [
        "from app import run\n\n\ndef test_at(go):\n    assert run(5) == \"few\"\n",
        "import app\n\n\ndef test_at(go):\n    assert app.run(5) == \"few\"\n",
    ] {
        assert_eq!(read("", call)?, ExposureClass::Exposed, "{call}");
        for store in [
            "    old, app.fee = app.fee, stand_in\n",
            "    app.fee: object = stand_in\n",
            "    for app.fee in [stand_in]:\n        pass\n",
        ] {
            assert_eq!(
                read(store, call)?,
                ExposureClass::WeaklyExposed,
                "{store}{call}"
            );
        }
    }
    Ok(())
}

/// The compared name holds the literal it was given only while the body stores
/// nothing into it and calls no method of it.
#[test]
fn an_expected_list_changed_in_place_supplies_no_input() -> Check {
    let test = |change: &str| {
        format!(
            "from app import run\nfrom other import swap\n\n\ndef test_at():\n    for want in [[\"few\"]]:\n{change}        assert run(5) == want\n"
        )
    };
    let other = [("other.py", "def swap():\n    return [\"many\"]\n")];
    assert_eq!(class(APP, &test(""), &other)?, ExposureClass::Exposed);
    for change in ["want[0] = swap()[0]", "want.extend(swap())"] {
        let test = test(&format!("        {change}\n"));
        assert_eq!(
            class(APP, &test, &other)?,
            ExposureClass::WeaklyExposed,
            "{test}"
        );
    }
    Ok(())
}

/// Of two tests of a plain forwarder, one tells nothing and the other, whose
/// check is not strong, catches the edit. The older rule's verdict stands.
#[test]
fn a_plain_forwarder_keeps_its_own_verdict() -> Check {
    let core = "def fee(size, on):\n    if size >= 5:\n        return \"many\" if on else \"few\"\n    return \"few\"\n\n\ndef run(size, on):\n    return fee(size, on)\n";
    let finding = classify(
        &[
            ("core.py", core),
            (
                "test_core.py",
                "from core import fee\n\n\ndef test_far():\n    assert fee(1, True) == \"few\"\n",
            ),
            (
                "test_app.py",
                "from core import run\n\n\ndef test_off():\n    assert run(5, False) == \"few\"\n\n\ndef test_on():\n    assert run(5, True) != \"many\"\n",
            ),
        ],
        "core.py",
        2,
        "    if size > 5:",
        "    if size >= 5:",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// The class of `limit > 2` added to `fee(size, limit)`, which `test_core.py`
/// calls below the limit only.
fn added_limit(run: &str, test: &str) -> Result<ExposureClass, String> {
    let core = format!(
        "def fee(size, limit=0):\n    if limit > 2:\n        return -1\n    return size\n\n\n{run}"
    );
    classify(
        &[
            ("core.py", &core),
            (
                "test_core.py",
                "from core import fee\n\n\ndef test_far():\n    assert fee(7, 1) == 7\n",
            ),
            (
                "test_app.py",
                &format!("from core import run\n\n\ndef test_run():\n    {test}\n"),
            ),
        ],
        "core.py",
        2,
        "    if limit > 9:",
        "    if limit > 2:",
    )
    .map(|finding| finding.class)
}

/// #22645: `run(7)` runs `fee(7, 3)`, so the literal is an input of `fee`.
#[test]
fn a_literal_the_forwarder_adds_is_an_input() -> Check {
    use ExposureClass::{Exposed, WeaklyExposed};
    let pinned = "assert run(7) == -1";
    for (run, test, expected) in [
        ("def run(size):\n    return fee(size, 3)\n", pinned, Exposed),
        (
            "def run(size):\n    return fee(size, limit=3)\n",
            pinned,
            Exposed,
        ),
        (
            "def run(size):\n    return fee(limit=3, size=size)\n",
            pinned,
            Exposed,
        ),
        (
            "def run(n):\n    out = fee(n, 3)\n    return out\n",
            pinned,
            Exposed,
        ),
        (
            "def run():\n    return fee(7, 3)\n",
            "assert run() == -1",
            Exposed,
        ),
        // The literal does not enter the arm.
        (
            "def run(size):\n    return fee(size, 1)\n",
            "assert run(7) == 7",
            WeaklyExposed,
        ),
        (
            "def run(size):\n    return fee(size, -3)\n",
            "assert run(7) == 7",
            WeaklyExposed,
        ),
        // Nothing pins the result.
        (
            "def run(size):\n    return fee(size, 3)\n",
            "assert run(7) is not None",
            WeaklyExposed,
        ),
        (
            "def run(size):\n    return fee(size, 3)\n",
            "run(7)",
            WeaklyExposed,
        ),
        (
            "def run(size):\n    return fee(size, 3)\n",
            "assert True",
            WeaklyExposed,
        ),
        // Not a literal, not the parameter's place, or a call that raises.
        (
            "def run(size):\n    return fee(size, len(\"abc\"))\n",
            pinned,
            WeaklyExposed,
        ),
        (
            "def run(limit):\n    return fee(3, limit)\n",
            pinned,
            WeaklyExposed,
        ),
        (
            "def run(size):\n    return fee(size, 3, 4)\n",
            pinned,
            WeaklyExposed,
        ),
        (
            "def run(size):\n    return fee(size, size=3)\n",
            pinned,
            WeaklyExposed,
        ),
        (
            "def run(size):\n    return fee(size, 1)\n",
            "assert run(7, 3) == -1",
            WeaklyExposed,
        ),
    ] {
        assert_eq!(added_limit(run, test)?, expected, "{run}{test}");
    }
    Ok(())
}
