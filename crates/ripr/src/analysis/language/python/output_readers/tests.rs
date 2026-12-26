use super::*;
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use std::path::Path;

const TOOL: &str = "from tape import Tape\n\n\ndef check(names):\n    if names:\n        print(\"hello\")\n    return 1\n\n\ndef main(argv):\n    return check(argv)\n\n\ndef report(names):\n    with Tape() as tape:\n        check(names)\n    return tape.text\n";

/// Whether no test of `test_module` reads what `check` prints.
fn unread(test_module: &str) -> Result<bool, String> {
    let owners = extract_owners(Path::new("app/tool.py"), TOOL);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "check")
        .ok_or("expected the check owner")?;
    let tests = extract_tests(Path::new("tests/test_tool.py"), test_module);
    if tests.is_empty() {
        return Err("the module must hold a test".to_string());
    }
    Ok(no_test_reads_output(TOOL, owner, &[], &tests, true))
}

#[test]
fn a_test_of_plain_names_reads_no_output() -> Result<(), String> {
    for (case, source) in [
        (
            "a literal call",
            "from app.tool import check\n\n\ndef test_a():\n    assert check([\"ax\"]) == 1\n",
        ),
        (
            "a file in tmp_path",
            "from app.tool import check\n\n\ndef test_a(tmp_path):\n    path = tmp_path / \"a.txt\"\n    path.write_text(\"K\")\n    assert check([str(path)]) == 1\n",
        ),
        (
            "a parametrized call through the module",
            "import pytest\nfrom app import tool\n\n\n@pytest.mark.parametrize(\"names, want\", [([\"ax\"], 1), ([\"b\"], 1)])\ndef test_a(names, want):\n    assert tool.check(names) == want\n",
        ),
        (
            "a quiet caller and a same-file helper",
            "from app.tool import main\n\n\ndef run(names):\n    return main(list(names))\n\n\ndef test_a():\n    assert run((\"ax\",)) == 1\n",
        ),
        (
            "a unittest class",
            "import unittest\nfrom app.tool import check\n\n\nclass T(unittest.TestCase):\n    def test_a(self):\n        self.assertEqual(check([\"ax\"]), 1)\n",
        ),
        (
            "an unrelated capture in another module",
            "from app.other import check\n\n\ndef test_a(capsys):\n    check(1)\n    assert capsys.readouterr().out == \"x\"\n",
        ),
    ] {
        assert!(unread(source)?, "{case}");
    }
    Ok(())
}

#[test]
fn a_test_that_may_capture_output_is_a_reader() -> Result<(), String> {
    for (case, source) in [
        (
            "an imported capture class",
            "from tape import Tape\nfrom app.tool import check\n\n\ndef test_a():\n    with Tape() as tape:\n        assert check([1]) == 1\n    assert tape.text == \"hello\\n\"\n",
        ),
        (
            "a capture class the test file defines",
            "from tape import Tape\nfrom app.tool import check\n\n\nclass Said(Tape):\n    pass\n\n\ndef test_a():\n    with Said() as tape:\n        assert check([1]) == 1\n    assert tape.text == \"hello\\n\"\n",
        ),
        (
            "a dataclass of the test file that captures output",
            "from dataclasses import dataclass, field\nfrom tape import Tape\nfrom app.tool import check\n\n\n@dataclass\nclass Said:\n    tape: object = field(default_factory=Tape)\n\n    def of(self, names):\n        self.tape.start()\n        check(names)\n        return self.tape.stop()\n\n\ndef test_a():\n    assert check([1]) == 1\n    assert Said().of([1]) == \"hello\\n\"\n",
        ),
        (
            "a capture object of the test file",
            "from tape import Tape\nfrom app.tool import check\n\nTAPE = Tape()\n\n\ndef test_a():\n    TAPE.start()\n    check([1])\n    assert TAPE.stop() == \"hello\\n\"\n",
        ),
        (
            "a capture class through the owner's module",
            "from app import tool\n\n\ndef test_a():\n    with tool.Tape() as tape:\n        assert tool.check([1]) == 1\n    assert tape.text == \"hello\\n\"\n",
        ),
        (
            "a caller that captures the output",
            "from app.tool import check, report\n\n\ndef test_a():\n    assert check([1]) == 1\n\n\ndef test_b():\n    assert report([1]) == \"hello\\n\"\n",
        ),
        (
            "a second test captures the output",
            "from app.tool import check, main\n\n\ndef test_a():\n    assert check([1]) == 1\n\n\ndef test_b(capsys):\n    main([1])\n    assert capsys.readouterr().out == \"hello\\n\"\n",
        ),
        (
            "a helper captures the output",
            "from tape import Tape\nfrom app.tool import check\n\n\ndef said(names):\n    with Tape() as tape:\n        check(names)\n    return tape.text\n\n\ndef test_a():\n    assert said([1]) == \"hello\\n\"\n",
        ),
        (
            "the module runs as a script",
            "import subprocess\nimport sys\n\n\ndef test_a():\n    assert subprocess.check_output([sys.executable, \"app/tool.py\"]) == b\"hello\\n\"\n",
        ),
        (
            "an autouse fixture",
            "import pytest\nfrom app.tool import check\n\n\n@pytest.fixture(autouse=True)\ndef said(capsys):\n    yield\n    assert capsys.readouterr().out == \"hello\\n\"\n\n\ndef test_a():\n    assert check([1]) == 1\n",
        ),
    ] {
        assert!(!unread(source)?, "{case}");
    }
    Ok(())
}
