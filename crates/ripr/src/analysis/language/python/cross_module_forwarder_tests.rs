#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A test that reaches a changed limit through a pure forwarder in another
//! project file (#21491): its input counts only when the forwarder certainly
//! runs the changed function with that input.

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
        body("def run(amount):\n    return fee(amount)\n"),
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
